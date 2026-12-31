//! Options panel, ported from stable (see NOTES "Options panel"): a 40 px icon sidebar and a 274 px scrolling column
//! (virtual units, 480 high) sliding in from the left. Labels are the English `OsuString` table read from the user's osu!.exe (`osm_assets::loc`),
//! settings are the `osu!.cfg` / `osu!.<user>.cfg` keys with stable's defaults.
//! Buttons are reported by `take_clicked` (the game runs them). Changes are written back on exit (`Options::save`).
//! shortcut: Run updater only flashes (there is no updater).
// osmium's NXUI interface: its Options parts
#[path = "extras/options.rs"]
mod extras;
use extras::{accounts_on, ACCOUNT, SERVER_NOTICE};
#[path = "extras/nxui/options.rs"]
mod nxui;
use crate::draw::{Canvas, Cmd};
use crate::notice::out_back;
use crate::select::wrapped_text;
use crate::skinned::{ease_out, Sp};
use crate::text_edit::{Edit, Key, TextEdit};
use nxui::{nxui_fade_top, nxui_pill, nxui_ramp2, nxui_ramp_rev, nxui_slide};
use osm_assets::{Image, Resources, SkinLookup};
use osm_audio::{EFFECT, MASTER, MUSIC, VOLUME};
use std::{
    collections::HashMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::{atomic::Ordering::Relaxed, Arc},
};

const PINK: [u8; 3] = [236, 117, 140];
const BLUE: [u8; 3] = [34, 153, 187];
const YELLOW: [u8; 3] = [255, 198, 23];
const WHITE: [u8; 3] = [255, 255, 255];
/// room the star before an osmium!-only option's label takes (`Item::special`)
const STAR_W: f32 = 14.0;
/// every panel background is (8,8,8)
const DARK: [f32; 3] = [8.0; 3];
/// content column width / element width
const COL: f32 = 274.0;
const ELEM: f32 = 244.0;
/// width of an add-on row's settings button, at the row's right end (osmium's own)
const GEAR_W: f32 = 20.0;
/// width of NXUI's reset button at a slider's / dropdown's right end (osmium's own)
const RESET_W: f32 = 16.0;

/// Lighten a colour by `f`.
fn lighten(c: [u8; 3], f: f32) -> [u8; 3] {
    let f = f * 0.5;
    c.map(|v| (v as f32 * (1.0 + 0.5 * f) + 255.0 * f).min(255.0) as u8)
}

/// The settings as stable stores them (`Key = Value` lines, bools as 0/1, enums by name), in load / insertion order (stable's dictionary).
#[derive(Default)]
pub struct Cfg {
    vals: HashMap<String, String>,
    order: Vec<String>,
    dir: PathBuf,
    /// session-only values: read and changed here, never saved (MyPcSucks' overrides)
    session: HashMap<String, String>,
}

/// The settings MyPcSucks turns off at load. Stable swaps in fresh bindables while the saved ones keep the file's values, so they are
/// off (and changeable) for the session only.
const MY_PC_SUCKS_OFF: [&str; 6] = [
    "ComboFire",
    "Shaders",
    "BloomSoftening",
    "HitLighting",
    "ComboBurst",
    "SnakingSliders",
];

/// `Environment.UserName` as stable puts it in the file name (invalid file name chars and dots removed).
fn user_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
        .chars()
        .filter(|c| !"<>:\"/\\|?*.".contains(*c) && !c.is_control())
        .collect()
}

/// `DateTime.Now.ToLongDateString()` (en-US): "Tuesday, November 3, 2026".
fn long_date() -> String {
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let t = osm_assets::local_now();
    format!(
        "{}, {} {}, {}",
        DAYS[t.weekday as usize % 7],
        MONTHS[(t.month - 1) as usize % 12],
        t.day,
        t.year
    )
}

impl Cfg {
    /// `osu!.cfg`, then `osu!.<user>.cfg` over it.
    pub fn load(inst: &Path) -> Self {
        let mut c = Self {
            dir: inst.to_path_buf(),
            ..Self::default()
        };
        for f in ["osu!.cfg".to_string(), format!("osu!.{}.cfg", user_name())] {
            for line in std::fs::read_to_string(inst.join(f))
                .unwrap_or_default()
                .lines()
            {
                if line.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = line.split_once('=') {
                    c.put(k.trim(), v.trim().to_string())
                }
            }
        }
        // (osmium's NXUI option under its earlier name)
        if c.str("Nxui").is_none() {
            if let Some(v) = c.vals.remove("Nxux") {
                c.order.retain(|k| k != "Nxux");
                c.put("Nxui", v)
            }
        }
        // stable reads it as an integer (only 1 is on)
        if c.str("MyPcSucks")
            .is_some_and(|v| v.trim().parse::<i32>() == Ok(1))
        {
            for k in MY_PC_SUCKS_OFF {
                c.session.insert(k.into(), "0".into());
            }
        }
        c
    }
    /// Stable's Songs folder (`BeatmapDirectory`, separators made the platform's, no trailing one): "Songs" (the default) is the one in
    /// this cfg's folder; any other value is used as it is (relative: to this cfg's folder), or, when no such folder exists, set back
    /// to the default.
    pub fn songs_folder(&mut self) -> PathBuf {
        let sep = std::path::MAIN_SEPARATOR;
        let v = self
            .str("BeatmapDirectory")
            .unwrap_or("Songs")
            .replace(['\\', '/'], &sep.to_string())
            .trim_end_matches(sep)
            .to_string();
        if v != "Songs" && self.dir.join(&v).is_dir() {
            return self.dir.join(v);
        }
        if v != "Songs" {
            self.set("BeatmapDirectory", "Songs".into())
        }
        self.dir.join("Songs")
    }
    fn put(&mut self, key: &str, v: String) {
        if self.vals.insert(key.to_string(), v).is_none() {
            self.order.push(key.to_string())
        }
    }
    /// Writes both files: keys with a `_` go to `osu!.cfg`, the rest to `osu!.<user>.cfg` under
    /// the `head` comment lines (`ConfigManager_*`), CRLF, each through a temp file renamed over the old one. The volumes are the live values.
    pub fn save(&self, head: [String; 4]) -> std::io::Result<()> {
        let name = self
            .str("Username")
            .filter(|s| !s.is_empty())
            .map_or_else(user_name, str::to_string);
        let mut user = format!(
            "# {}\r\n# {}\r\n\r\n# {}\r\n# {}\r\n\r\n",
            head[0].replace("{0}", &name),
            head[1].replace("{0}", &long_date()),
            head[2],
            head[3]
        );
        let mut global = String::new();
        let vols = ["VolumeUniversal", "VolumeEffect", "VolumeMusic"]
            .into_iter()
            .filter(|k| !self.vals.contains_key(*k));
        for k in self.order.iter().map(String::as_str).chain(vols) {
            let v = Self::volume(k).map_or_else(
                || self.vals[k].clone(),
                |i| VOLUME[i].load(Relaxed).to_string(),
            );
            let _ = write!(
                if k.contains('_') {
                    &mut global
                } else {
                    &mut user
                },
                "{k} = {v}\r\n"
            );
        }
        for (f, text) in [
            (format!("osu!.{}.cfg", user_name()), user),
            ("osu!.cfg".to_string(), global),
        ] {
            let path = self.dir.join(f);
            // the browser build has one game per page storage and no process ids
            #[cfg(target_os = "wasi")]
            let tmp = path.with_extension("cfg.tmp");
            #[cfg(not(target_os = "wasi"))]
            let tmp = path.with_extension(format!("cfg.{}", std::process::id()));
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, &path)?;
        }
        Ok(())
    }
    fn volume(key: &str) -> Option<usize> {
        match key {
            "VolumeUniversal" => Some(MASTER),
            "VolumeEffect" => Some(EFFECT),
            "VolumeMusic" => Some(MUSIC),
            _ => None,
        }
    }
    pub fn str(&self, key: &str) -> Option<&str> {
        self.session
            .get(key)
            .or_else(|| self.vals.get(key))
            .map(String::as_str)
    }
    pub fn bool(&self, key: &str, def: bool) -> bool {
        self.str(key)
            .map_or(def, |v| v == "1" || v.eq_ignore_ascii_case("true"))
    }
    /// the three volumes are the live `osm_audio::VOLUME` values (the overlay and this panel share them, like stable's bindables)
    pub fn num(&self, key: &str, def: f64) -> f64 {
        if let Some(i) = Self::volume(key) {
            return VOLUME[i].load(Relaxed) as f64;
        }
        self.str(key).and_then(|v| v.parse().ok()).unwrap_or(def)
    }
    pub fn set(&mut self, key: &str, v: String) {
        if let (Some(i), Ok(n)) = (Self::volume(key), v.parse::<f64>()) {
            VOLUME[i].store(n.round() as i32, Relaxed)
        }
        // stable's change hooks: bloom softening needs shaders (turning it on turns them on), shaders off turns it off
        let on = v == "1";
        if let Some(s) = self.session.get_mut(key) {
            *s = v
        } else {
            self.put(key, v)
        }
        match key {
            "BloomSoftening" if on => self.set("Shaders", "1".into()),
            "Shaders" if !on => self.set("BloomSoftening", "0".into()),
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    Light,
    Regular,
    Bold,
    Awesome,
}

enum Kind {
    /// tab section with its FontAwesome icon
    Section {
        icon: char,
    },
    /// group header
    Sub,
    Check {
        key: &'static str,
        def: bool,
    },
    /// `live`: applied while dragging
    Slider {
        key: &'static str,
        def: f64,
        min: f64,
        max: f64,
        int: bool,
        live: bool,
    },
    /// `reset`: false for the language list (never "changed")
    Drop {
        key: &'static str,
        def: String,
        opts: Vec<(String, String)>,
        reset: bool,
    },
    Button {
        colour: [u8; 3],
    },
    Label {
        colour: [u8; 3],
    },
    /// a text box under its label: the sign-in username (0) or password (1, typed as '*'), the chat ignore list (2) or highlight words (3),
    /// the server of an account being added (4)
    Field {
        which: usize,
    },
    /// "Logged in as …": a click opens the user's profile
    Link,
    /// signing in: a spinner 244 × 30 in a random default colour; a click signs out
    Spinner {
        colour: [u8; 3],
    },
    /// the version block at the very end, in place of stable's build line (20 high, 12 pt centred in 244):
    /// "osmium!" 12 pt over "based on <game build>" (label) and the build info (`BUILD`) 9 pt, each line centred horizontally, the block
    /// vertically, 10 units of padding.
    /// Stable's click (changelog URL) is not wired.
    Version,
    /// skin preview above the skin dropdown (244 × 80); a click shows the next sprite set (`Options::preview`)
    SkinPreview,
}

/// compiler, profile + target, build time + commit (lines separated by '|'; build.rs)
const BUILD: &str = env!("OSMIUM_BUILD");

struct Item {
    kind: Kind,
    label: String,
    terms: Vec<String>,
    parent: Option<usize>,
    hidden: bool,
    /// greyed out and not clickable: this device can't do it (stable's disabled controls, e.g. its compatibility mode checkbox)
    off: bool,
    /// checkbox tooltip; for sliders the value suffix (the tooltip is value + suffix, none without a suffix)
    tip: String,
    /// layout of this frame (virtual units, content coordinates before scrolling)
    x: f32,
    y: f32,
    h: f32,
    /// last click / toggle (checkbox pop, button flash), hover start (buttons)
    t_click: f64,
    t_hover: Option<f64>,
    /// slider nub animation: (from fraction, start); value shown while a non-live slider is dragged
    nub: (f32, f64),
    pending: Option<f64>,
    /// an add-on's row: the settings button at its end, opening the overlay of its settings group (None: greyed out, nothing to set)
    gear: Option<Option<usize>>,
    /// an osmium!-only option outside the Special, Add-ons and sign-in sections: a star before its label
    special: bool,
}

/// Where the panel can be opened at: the Skin subsection, the song select star filter, or (osmium's own) the Add-ons section.
enum Jump {
    Skin,
    SongSelect,
    Addons,
}

/// The add-on settings overlay: the group it lists, when it opened, the panel's own scroll (the overlay scrolls in its place).
struct View {
    sub: usize,
    at: f64,
    main_scroll: Scroll,
}

/// Scroll container physics (elasticity 2): position, velocity (px/ms) and decay.
pub(crate) struct Scroll {
    pub(crate) pos: f32,
    pub(crate) vel: f32,
    pub(crate) decay: f32,
    pub(crate) max: f32,
}

/// A scroll area's drag-scrolling, kept for the area's lifetime: the press point, whether that press was within the area (`arm`), a
/// drag refused until the release, the drag itself (started, on the scrollbar thumb, mouse y and scroll position it started from), the
/// last mouse y the speed is measured from (kept after a thumb drag, as stable's is) and ms since the speed last changed.
#[derive(Default)]
pub(crate) struct DragPan {
    press: Option<(f32, f32)>,
    within: bool,
    refused: bool,
    on: bool,
    thumb: bool,
    y0: f32,
    from: f32,
    last: Option<f32>,
    idle: f32,
}

impl DragPan {
    /// A left press at `m`; `within`: it may start a drag (inside the area, on whatever the area needs a press on).
    pub(crate) fn arm(&mut self, m: (f32, f32), within: bool) {
        (self.press, self.within) = (Some(m), within)
    }

    /// One update with the mouse at `m`, the button `held`, `dt` ms; `contained`: the mouse is over the area, `on_thumb`: over its
    /// scrollbar thumb; `thumb_k`: content units per thumb unit. Each frame the mouse is off the press point drives the drag; it starts
    /// there if the press was within and the mouse is on the thumb (thumb mode) or over the area (else refused until the release),
    /// taking its origins then (the start compensates a current overscroll). The content follows the mouse with half-strength
    /// overscroll, the thumb maps its travel onto the range (clamped); velocity = smoothed mouse speed (in mouse units in both modes,
    /// so a thumb drag coasts against the drag, as stable's does), weight 0.9^ms when reversing / speeding up else 0.95^ms, decay
    /// −max(0.5, 0.996 − 0.002/|v|); release: v ·= 0.95^max(0, ms idle − 66).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update(
        &mut self,
        sc: &mut Scroll,
        m: (f32, f32),
        held: bool,
        contained: bool,
        on_thumb: bool,
        dt: f32,
        thumb_k: f32,
    ) {
        if !held {
            if std::mem::take(&mut self.on) {
                if !self.thumb {
                    self.last = None
                }
                sc.vel *= 0.95f32.powf((self.idle - 66.0).max(0.0));
                self.idle = 0.0;
            }
            (self.press, self.within, self.refused) = (None, false, false);
            return;
        }
        if self.press.is_none_or(|p| p == m) || self.refused {
            return;
        }
        if !self.on {
            if !self.within || (!on_thumb && !contained) {
                self.refused = true;
                return;
            }
            let p = sc.pos;
            (self.on, self.thumb, self.idle, self.y0, self.from) =
                (true, on_thumb, 0.0, m.1, p + (p - p.clamp(0.0, sc.max)));
        }
        self.within = false;
        sc.decay = if sc.vel == 0.0 {
            0.5
        } else {
            -(0.996 - 0.002 / sc.vel.abs()).max(0.5)
        };
        if let Some(last) = self.last.filter(|_| dt > 0.0) {
            self.idle += dt;
            let v = (last - m.1) / self.idle;
            if v != 0.0 {
                let k = if v.signum() == -sc.vel.signum() || v.abs() > sc.vel.abs() {
                    0.9f32
                } else {
                    0.95
                }
                .powf(self.idle);
                sc.vel = sc.vel * k + (1.0 - k) * v;
                self.idle = 0.0;
            }
        }
        self.last = Some(m.1);
        sc.pos = if self.thumb {
            (self.from + (m.1 - self.y0) * thumb_k).clamp(0.0, sc.max)
        } else {
            let t = self.from + (self.y0 - m.1);
            t.clamp(0.0, sc.max) * 0.5 + t * 0.5
        };
    }
    /// A frame with no drag event (the mouse held where it is): only the idle time runs.
    pub(crate) fn stall(&mut self, dt: f32) {
        if self.on && self.last.is_some() && dt > 0.0 {
            self.idle += dt
        }
    }
    /// Moving the content (the area's own scrolling stops meanwhile).
    pub(crate) fn dragging(&self) -> bool {
        self.on
    }
    /// A press within the area is held (it may still become a drag), or a drag runs.
    pub(crate) fn armed(&self) -> bool {
        self.on || (self.within && !self.refused)
    }
}

/// A scroll area's scrollbar thumb as last drawn (virtual x, y, w, h), kept only while it shows (alpha > 0.001). Stable hover-tests a
/// sprite against where it was last drawn, at the end of the frame's update (after its clicks and drags): this frame's hover.
pub(crate) fn thumb_hit(drawn: Option<[f32; 4]>, m: (f32, f32)) -> bool {
    drawn.is_some_and(|[x, y, w, h]| m.0 >= x && m.0 < x + w && m.1 >= y && m.1 < y + h)
}

impl Scroll {
    pub(crate) fn target(&self) -> f32 {
        if self.decay < 0.0 {
            self.pos + (self.vel.signum() * 0.01 - self.vel) / (-self.decay).ln()
        } else if self.decay > 0.0 {
            self.pos + self.vel / self.decay * (self.vel / 2.0) * self.vel.signum()
        } else {
            self.pos
        }
    }
    pub(crate) fn go(&mut self, to: f32, decay: f32) {
        self.decay = if decay == 0.0 { -0.98 } else { decay };
        let n = to - self.pos;
        self.vel = if self.decay < 0.0 {
            n.signum() * 0.01 - n * (-self.decay).ln()
        } else {
            n.signum() * (n * self.decay * 2.0).abs().sqrt()
        };
    }
    pub(crate) fn step(&mut self, dt: f32) {
        if dt <= 0.0 || (self.vel.abs() <= 0.01 && self.pos == self.pos.clamp(0.0, self.max)) {
            return;
        }
        let fr = dt / (1000.0 / 60.0);
        let mut num = self.vel;
        let off = self.pos.clamp(0.0, self.max) - self.pos;
        if off != 0.0 {
            let k = 0.6f32;
            if self.vel.signum() != off.signum() {
                self.vel *= k.powf(fr)
            }
            num = if self.vel != num {
                (self.vel - num) / (fr * k.ln())
            } else {
                self.vel
            };
        } else if self.decay < 0.0 {
            let d = -self.decay;
            let t = if self.vel.abs() <= 0.01 {
                0.0
            } else {
                ((0.01 / self.vel.abs()).ln() / d.ln()).min(dt)
            };
            self.vel *= d.powf(t);
            num = if t > 0.0 && self.vel != num {
                (self.vel - num) / (t * d.ln())
            } else {
                self.vel
            };
            num *= t / dt;
        } else if self.decay > 0.0 {
            let stop = self.vel.abs() / self.decay;
            self.vel = if self.vel > 0.0 {
                (self.vel - self.decay * dt).max(0.0)
            } else {
                (self.vel + self.decay * dt).min(0.0)
            };
            num = (num + self.vel) * (stop / dt).min(1.0) / 2.0;
        }
        if num.abs() <= 0.01 && self.vel.abs() <= 0.01 && off.abs() < 0.5 {
            self.pos = self.pos.clamp(0.0, self.max);
            self.vel = 0.0;
            self.decay = -0.98;
            return;
        }
        num += (off - off * 0.99f32.powf(dt)) / dt;
        self.pos += num * dt;
    }
}

/// A drag-scroll of a scroll area: mouse y and scroll position where it started, on the scrollbar thumb (else the content).
pub(crate) struct Grab {
    y0: f32,
    from: f32,
    thumb: bool,
}

/// pScrollableArea's drag-scrolling (left button): where the button went down, whether that was inside the area, the drag, the mouse
/// y its speed is measured from (kept after a thumb drag, as in stable), ms since the speed last changed, a drag refused until the release.
#[derive(Default)]
pub(crate) struct Drag {
    press_at: Option<(f32, f32)>,
    clicked_in: bool,
    pub(crate) grab: Option<Grab>,
    last: Option<f32>,
    idle: f32,
    checked: bool,
}

impl Drag {
    /// A press inside the area (`press_in`) can start a drag once the mouse leaves the press point: on the 6-wide `thumb` (x, y, height)
    /// it drags the thumb, elsewhere in `area` (virtual x0, y0, x1, y1) the content follows the mouse (past the ends at half strength).
    /// The speed is the mouse's, smoothed; on release it carries on (less 0.95 per ms the mouse stood still beyond 66 ms). Dragging the
    /// thumb measures the speed the content way, so a thumb drag flings the other way on release, as stable's does.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update(
        &mut self,
        sc: &mut Scroll,
        buttons: i32,
        pressed: i32,
        m: (f32, f32),
        press_in: bool,
        taken: bool,
        area: [f32; 4],
        thumb: Option<(f32, f32, f32)>,
        dt: f32,
    ) {
        // (a press in the list lands on one of its rows)
        if pressed & 1 != 0 {
            (self.press_at, self.clicked_in) = (Some(m), press_in);
            if press_in {
                crate::click::landed()
            }
        }
        let on_thumb =
            thumb.is_some_and(|(x, y, h)| m.0 >= x && m.0 < x + 6.0 && m.1 >= y && m.1 < y + h);
        if buttons & 1 == 0 {
            if let Some(g) = self.grab.take() {
                if !g.thumb {
                    self.last = None
                }
                sc.vel *= 0.95f32.powf((self.idle - 66.0).max(0.0));
                self.idle = 0.0;
            }
            (self.press_at, self.clicked_in, self.checked) = (None, false, false);
            return;
        }
        if self.press_at.is_none_or(|p| p == m) || self.checked || taken {
            return;
        }
        if self.grab.is_none() {
            let in_area = m.0 >= area[0] && m.0 < area[2] && m.1 >= area[1] && m.1 < area[3];
            if !self.clicked_in || (!on_thumb && !in_area) {
                self.checked = true;
                return;
            }
            let from = sc.pos + (sc.pos - sc.pos.clamp(0.0, sc.max));
            (self.grab, self.idle) = (
                Some(Grab {
                    y0: m.1,
                    from,
                    thumb: on_thumb,
                }),
                0.0,
            );
        }
        let Some(g) = &self.grab else { return };
        self.clicked_in = false;
        sc.decay = if sc.vel == 0.0 {
            0.5
        } else {
            -(0.996 - 0.002 / sc.vel.abs()).max(0.5)
        };
        if let Some(last) = self.last.filter(|_| dt > 0.0) {
            self.idle += dt;
            let v = (last - m.1) / self.idle;
            if v != 0.0 {
                let k = if v.signum() == -sc.vel.signum() || v.abs() > sc.vel.abs() {
                    0.9f32
                } else {
                    0.95
                }
                .powf(self.idle);
                self.idle = 0.0;
                sc.vel = sc.vel * k + (1.0 - k) * v;
            }
        }
        self.last = Some(m.1);
        // (stable's thumb drag clamps fully, the content drag halfway)
        let (t, clamp) = match thumb.filter(|_| g.thumb) {
            Some((_, _, h)) => (
                g.from + (m.1 - g.y0) * sc.max / (area[3] - area[1] - h - 4.0),
                1.0,
            ),
            None => (g.from + (g.y0 - m.1), 0.5),
        };
        sc.pos = t.clamp(0.0, sc.max) * clamp + t * (1.0 - clamp);
    }
}

/// A pressed control: a row (its control, or the reset strip left of it) or an option of the open dropdown.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Press {
    Row(usize),
    Option(usize),
}

/// One frame of input (window px; `wheel` in notches, + = up).
pub struct In<'a> {
    pub mouse: (f32, f32),
    pub left: bool,
    pub wheel: f32,
    /// key presses for the search box
    pub edits: &'a [Edit],
    pub escape: bool,
    pub left_key: bool,
    pub right_key: bool,
}

struct Tex {
    full: Sp,
    empty: Sp,
    b_left: Sp,
    b_mid: Sp,
    b_right: Sp,
    spinner: Option<Sp>,
}

const PREVIEW_H: f32 = 80.0;
/// One cell per entry, `|`-separated layers sharing the cell's scale, `(r,g,b)` = tint; `{default}` / `{score}` = the skin's
/// HitCirclePrefix / ScorePrefix
const PREVIEW_SETS: [&[&str]; 4] = [
    &[
        "hitcircle(0,78,155)|hitcircleoverlay|{default}-1",
        "hit50",
        "hit100",
        "hit300",
    ],
    &["hit0", "hit100k", "hit300g"],
    &[
        "{default}-0",
        "{default}-1",
        "{default}-2",
        "{default}-3",
        "{default}-4",
        "{default}-5",
    ],
    &[
        "{score}-0",
        "{score}-1",
        "{score}-2",
        "{score}-3",
        "{score}-4",
        "{score}-5",
    ],
];

/// A preview layer: x in the 244-wide element (centred at y 40), scale, tint.
#[derive(Clone)]
struct PvSprite {
    sp: Sp,
    x: f32,
    scale: f32,
    col: [u8; 3],
}

/// Every set laid out for the current skin, the one shown, and what is on screen: (sprites, shown at, replaced at).
struct Preview {
    sets: Vec<Vec<PvSprite>>,
    set: usize,
    shown: Vec<(Vec<PvSprite>, f64, Option<f64>)>,
}

impl Preview {
    fn new(skin: &SkinLookup) -> Self {
        let mut p = Self {
            sets: vec![],
            set: 0,
            shown: vec![],
        };
        p.load(skin);
        p.shown.push((p.sets[0].clone(), f64::MIN, None));
        p
    }

    /// layout for every set. Cell i of n is centred at x (i+1)·244/(n+1) (integer maths) and its layers share
    /// scale min(1, (244/(n+1)) / (w/1.6), 80 / (h/1.6)), w/h = texture size / DPI scale (integer). Missing textures draw nothing.
    fn load(&mut self, skin: &SkinLookup) {
        let ini = osm_assets::skin::SkinIni::load(skin.skin_dir.as_deref());
        let (hit, score) = (ini.font("HitCirclePrefix"), ini.font("ScorePrefix"));
        self.sets = PREVIEW_SETS
            .iter()
            .map(|cells| {
                let n = cells.len() as i32;
                let mut out = vec![];
                for (i, cell) in cells.iter().enumerate() {
                    let x = ((i as i32 + 1) * 244 / (n + 1)) as f32;
                    let mut scale = 1.0f32;
                    let mut layers = vec![];
                    for layer in cell.split('|') {
                        let (name, col) = match layer.split_once('(') {
                            Some((nm, c)) => {
                                let v: Vec<u8> = c
                                    .trim_end_matches(')')
                                    .split(',')
                                    .filter_map(|p| p.parse().ok())
                                    .collect();
                                (nm, [v[0], v[1], v[2]])
                            }
                            None => (layer, WHITE),
                        };
                        let name = name.replace("{default}", &hit).replace("{score}", &score);
                        // osmium's own: a skin's own first animation frame (`hit50-0`), as gameplay draws it; stable loads only the static
                        // image, which animated skins often leave blank
                        let frame = crate::extras::enabled()
                            .then(|| skin.find(&format!("{name}-0")))
                            .flatten()
                            .filter(|f| f.source == osm_assets::Source::Skin);
                        let Some(f) = frame.or_else(|| skin.find(&name)) else {
                            continue;
                        };
                        let (w, h) = ((f.img.w / f.scale) as f32, (f.img.h / f.scale) as f32);
                        scale = scale
                            .min(((244 / (n + 1)) as f32 / (w / 1.6)).min(PREVIEW_H / (h / 1.6)));
                        layers.push(PvSprite {
                            sp: Sp {
                                img: Arc::new(f.img),
                                scale: f.scale,
                            },
                            x,
                            scale: 1.0,
                            col,
                        });
                    }
                    out.extend(layers.into_iter().map(|p| PvSprite { scale, ..p }));
                }
                out
            })
            .collect();
    }

    /// Replace what is on screen with the current set (the old sprites fade out).
    fn show(&mut self, now: f64) {
        self.shown.retain(|s| s.2.is_none_or(|d| now - d < 100.0));
        for s in &mut self.shown {
            s.2.get_or_insert(now);
        }
        self.shown.push((self.sets[self.set].clone(), now, None));
    }
}

pub struct Options {
    items: Vec<Item>,
    pub cfg: Cfg,
    /// key bindings (`keyXxx` in the cfg; `save` them back after a change)
    pub binds: crate::bindings::Bindings,
    /// label key of the button clicked this frame (`take_clicked`)
    clicked: Option<String>,
    /// English `OsuString` table (key → text, `\n` as newlines)
    loc: HashMap<String, String>,
    tex: Option<Tex>,
    preview: Preview,
    fonts: HashMap<Face, fontdue::Font>,
    text: HashMap<(Face, String, u32, u32), Arc<Image>>,
    /// "Options", "Change the way osu! behaves", "Type to search!"
    title: [String; 3],
    open: bool,
    first: bool,
    /// NXUI: when the panel last started opening / closing, and its width and alpha then
    nxui_move: (f64, f32, f32),
    /// scroll there on the next update
    jump: Option<Jump>,
    /// stable's login-only mode (the panel opened for signing in after the intro): only the General > Sign In section, no section tabs,
    /// no search; cleared by opening the panel normally (Options button, Ctrl+O)
    login_only: bool,
    /// the sign-in section's state, the two boxes' texts (username, password), the focused box (since when) and its caret
    login: Login,
    fields: [String; 5],
    focus: Option<usize>,
    focus_at: f64,
    field_edit: TextEdit,
    /// osmium's Accounts list: "Add account..." picked (the form has a Server box) until a sign-in succeeds; an entry picked in the list
    /// (applied on the next update); the server changed (`take_server_change`)
    adding: bool,
    account_pick: Option<String>,
    server_changed: bool,
    /// a notification for the game to show (`take_notice`)
    notice: Option<String>,
    /// a sign-in asked for (username, password MD5), for `take_login`; when a successful one closes the login-only panel
    login_request: Option<(String, String)>,
    close_at: Option<f64>,
    /// the saved password's MD5 (stable keeps it encrypted; here it is the hash), None: none
    pub password: Option<String>,
    /// no bancho server (`bancho::offline`): never signed in; the Sign In section only names the player
    offline: bool,
    /// open width (0..275) and alpha
    w: f32,
    a: f32,
    scroll: Scroll,
    /// sidebar width 40..140 and its timer
    side: f32,
    side_t: f32,
    /// search text; when nothing last matched, and the random tilt (rad) then given to the text and the icon
    search: String,
    search_shake: f64,
    search_tilt: [f32; 2],
    search_edit: TextEdit,
    /// hovered row; highlight bar (y, h) animating from → to since t; bar fade (start, fading in)
    hover: Option<usize>,
    bar: ([f32; 2], [f32; 2], f64),
    bar_fade: (f64, bool),
    active: Option<usize>,
    active_t: Vec<f64>,
    /// slider being pressed: (item, mouse at press (virtual), dragging)
    drag: Option<(usize, (f32, f32), bool)>,
    /// open dropdown and when it opened; the hovered option
    drop: Option<(usize, f64)>,
    drop_hov: Option<usize>,
    /// press waiting for its release (every control here clicks on release): what was pressed and where (virtual)
    pressed: Option<(Press, (f32, f32))>,
    /// closing dropdown: (item, closed at, open age at the close)
    drop_close: Option<(usize, f64, f64)>,
    /// the column's drag-scrolling
    pan: DragPan,
    /// the panel's back button (layer style, in the manager whose alpha is the panel's slide alpha); closes the panel
    back: crate::back::BackButton,
    /// (beat index, beat length) of the music, set by the caller each frame: the back chevron's heartbeat
    pub beat: Option<(i64, f64)>,
    prev_left: bool,
    last_t: f64,
    last_input: f64,
    last_move: f64,
    prev_mouse: (f32, f32),
    /// the mouse as last seen by `other_input` (a dialog over the panel has the input)
    other_mouse: (f32, f32),
    inst: PathBuf,
    /// the English table (osu!.exe) every language is laid over
    english: Vec<(String, String)>,
    /// language of `loc`, and a missing language file being downloaded (name, thread)
    lang: String,
    lang_job: Option<(String, std::thread::JoinHandle<bool>)>,
    /// bumped whenever `loc` changes language, for screens that keep a copy of `strings()` (stable reloads the current mode)
    pub lang_gen: u32,
    /// the GL context is GLES (stable: on ANGLE): the compatibility-mode warning shows; a resolution picked from the list (`take_resolution`)
    pub gles: bool,
    resolution: Option<String>,
    /// the open add-on settings overlay, and its left edge's offset from the column's (centred on the screen)
    view: Option<View>,
    view_x: f32,
}

/// The sign-in section: the form, a spinner while signing in (in one of stable's default colours), or who is signed in.
#[derive(Clone, PartialEq)]
pub enum Login {
    Form,
    Connecting([u8; 3]),
    SignedIn(String),
}

/// The setting each text box edits (the password box: none, it is kept as `Options::password`).
const FIELD_KEYS: [Option<&str>; 5] = [
    Some("Username"),
    None,
    Some("IgnoreList"),
    Some("HighlightWords"),
    None,
];

/// A saved password as its MD5 (32 hex digits); anything else (stable's encrypted one) counts as none.
fn saved_md5(p: &str) -> Option<String> {
    (p.len() == 32 && p.bytes().all(|b| b.is_ascii_hexdigit())).then(|| p.to_lowercase())
}

/// A dropdown row with this value is a group header: not picked, no hover (stable's options with a null value).
pub const DROP_HEADER: &str = "\u{1}";

/// Builds the tree in stable's order.
struct Tree<'a> {
    loc: &'a HashMap<String, String>,
    next: &'a HashMap<String, String>,
    items: Vec<Item>,
    sec: Option<usize>,
    sub: Option<usize>,
    adv: bool,
}

impl Tree<'_> {
    fn l(&self, k: &str) -> String {
        self.loc.get(k).cloned().unwrap_or_else(|| k.to_string())
    }
    fn push(&mut self, kind: Kind, label: String, terms: Vec<String>) -> usize {
        let parent = match kind {
            Kind::Section { .. } | Kind::Version => None,
            Kind::Sub => self.sec,
            _ => self.sub,
        };
        let terms = terms
            .into_iter()
            .chain([label.clone()])
            .map(|t| t.to_lowercase())
            .collect();
        self.items.push(Item {
            kind,
            label,
            terms,
            parent,
            hidden: false,
            off: false,
            tip: String::new(),
            x: 0.0,
            y: 0.0,
            h: 0.0,
            t_click: f64::MIN,
            t_hover: None,
            nub: (f32::NAN, 0.0),
            pending: None,
            gear: None,
            special: false,
        });
        self.items.len() - 1
    }
    /// `icon_name`: the icon's name, also a search term in stable
    fn section(&mut self, key: &str, icon: u32, icon_name: &str) {
        let l = self.l(key);
        let i = self.push(
            Kind::Section {
                icon: char::from_u32(icon).unwrap_or(' '),
            },
            l,
            vec![icon_name.into(), key.into()],
        );
        self.sec = Some(i);
        self.adv = false
    }
    fn sub(&mut self, key: &str, extra: &[&str], adv: bool) {
        let l = self.l(key).to_uppercase();
        let i = self.push(
            Kind::Sub,
            l,
            std::iter::once(key.to_string())
                .chain(extra.iter().map(|s| s.to_string()))
                .collect(),
        );
        self.sub = Some(i);
        self.adv = adv
    }
    /// checkbox labelled by an `OsuString`; its tooltip (search term) is the next table entry
    fn check(&mut self, label: &str, key: &'static str, def: bool) {
        let (l, tip) = (
            self.l(label),
            self.next.get(label).cloned().unwrap_or_default(),
        );
        let i = self.push(Kind::Check { key, def }, l, vec![label.into(), tip.clone()]);
        self.items[i].tip = tip
    }
    fn check_lit(&mut self, label: &str, tip: &str, key: &'static str, def: bool) {
        let i = self.push(Kind::Check { key, def }, label.into(), vec![tip.into()]);
        self.items[i].tip = tip.into()
    }
    #[allow(clippy::too_many_arguments)]
    fn slider(
        &mut self,
        label: &str,
        key: &'static str,
        def: f64,
        min: f64,
        max: f64,
        int: bool,
        live: bool,
        suffix: &str,
    ) {
        let l = self.l(label);
        let i = self.push(
            Kind::Slider {
                key,
                def,
                min,
                max,
                int,
                live,
            },
            l,
            vec![label.into()],
        );
        self.items[i].tip = suffix.into()
    }
    fn drop(&mut self, label: &str, key: &'static str, def: &str, opts: Vec<(String, String)>) {
        let l = self.l(label);
        let terms = std::iter::once(label.to_string())
            .chain(opts.iter().map(|o| o.0.clone()))
            .collect();
        self.push(
            Kind::Drop {
                key,
                def: def.into(),
                opts,
                reset: true,
            },
            l,
            terms,
        );
    }
    /// a dropdown whose options are filled in after it is built (skins, audio devices): they are not search terms
    fn drop_late(
        &mut self,
        label: &str,
        key: &'static str,
        def: &str,
        opts: Vec<(String, String)>,
    ) {
        let l = self.l(label);
        self.push(
            Kind::Drop {
                key,
                def: def.into(),
                opts,
                reset: true,
            },
            l,
            vec![label.into()],
        );
    }
    /// options whose text is an `OsuString`
    fn opts(&self, o: &[(&str, &str)]) -> Vec<(String, String)> {
        o.iter().map(|&(t, v)| (self.l(t), v.to_string())).collect()
    }
    fn button(&mut self, label: &str, colour: [u8; 3]) {
        let l = self.l(label);
        self.push(Kind::Button { colour }, l, vec![label.into()]);
    }
    fn label(&mut self, text: String, colour: [u8; 3], hidden: bool) {
        let i = self.push(Kind::Label { colour }, text, vec![]);
        self.items[i].hidden = hidden
    }
    /// marks the last item an osmium!-only option (`Item::special`)
    fn star(&mut self) {
        self.items.last_mut().unwrap().special = true
    }
    fn field(&mut self, label: &str, which: usize) {
        let l = self.l(label);
        self.push(Kind::Field { which }, l, vec![label.into()]);
    }
}

/// A cfg key that lives for the run (the add-ons' option keys are made at run time; each distinct one is leaked once).
fn interned(k: &str) -> &'static str {
    static KEYS: std::sync::Mutex<Option<std::collections::HashSet<&'static str>>> =
        std::sync::Mutex::new(None);
    let mut g = KEYS.lock().unwrap();
    let set = g.get_or_insert_default();
    if let Some(&s) = set.get(k) {
        return s;
    }
    let s: &'static str = Box::leak(k.to_string().into_boxed_str());
    set.insert(s);
    s
}

/// shown only while the frame limiter is Unlimited (re-checked every update)
const LIMITER_WARNING: &str =
    "Using unlimited frame limiter can lead to stutters. \"Optimal\" is recommended.";

/// `offline`: no bancho server, so no Online section and the sign-in is just the player name (see `Options::offline`).
/// `accounts`: the Accounts dropdown's options and its value (none with it off); `adding`: an account is being added (the Server box).
fn tree(
    loc: &[(String, String)],
    cfg: &Cfg,
    skins: Vec<String>,
    login: &Login,
    offline: bool,
    accounts: Option<(Vec<(String, String)>, String)>,
    adding: bool,
) -> Vec<Item> {
    let map: HashMap<String, String> = loc
        .iter()
        .map(|(k, v)| (k.clone(), v.replace("\\n", "\n")))
        .collect();
    let next: HashMap<String, String> = loc
        .windows(2)
        .map(|w| (w[0].0.clone(), w[1].1.replace("\\n", "\n")))
        .collect();
    let mut t = Tree {
        loc: &map,
        next: &next,
        items: vec![],
        sec: None,
        sub: None,
        adv: false,
    };
    let mut adv = vec![];
    macro_rules! adv_sub { ($($a:tt)*) => {{ t.sub($($a)*, true); adv.push(t.sub.unwrap()); }} }
    t.section("Options_General", 0xf013, "gear");
    t.sub("General_Login", &[], false);
    // osmium's own: the Accounts list picks the server (and its saved sign-in)
    let listed = accounts.is_some();
    if let Some((opts, cur)) = accounts {
        t.push(
            Kind::Drop {
                key: ACCOUNT,
                def: cur,
                opts,
                reset: false,
            },
            "Account".into(),
            vec!["account".into(), "server".into()],
        );
    }
    match login {
        // offline: the name offline plays are saved under; Sign In (or Enter) takes it
        // (with the Accounts list its button reads "Done": "None" signs in nowhere)
        _ if offline && !adding => {
            t.field("Options_Username", 0);
            if listed {
                t.push(
                    Kind::Button { colour: BLUE },
                    "Done".into(),
                    vec!["General_Login".into()],
                );
            } else {
                t.button("General_Login", BLUE)
            }
        }
        Login::SignedIn(name) => {
            let l = t.l("Options_LoggedIn").replace("{0}", name);
            t.push(Kind::Link, l, vec![]);
        }
        Login::Connecting(colour) => {
            t.push(Kind::Spinner { colour: *colour }, String::new(), vec![]);
        }
        Login::Form => {
            if adding {
                t.field("Server", 4);
                let i = t.push(
                    Kind::Label { colour: YELLOW },
                    "Connecting to ppy.sh is not supported. Please use another server.".into(),
                    vec![SERVER_NOTICE.into()],
                );
                t.items[i].hidden = true;
            }
            t.field("Options_Username", 0);
            t.field("Options_Password", 1);
            let (ru, rp) = (
                t.l("Options_RememberUsername"),
                t.l("Options_RememberPassword"),
            );
            t.check_lit(&ru, "", "SaveUsername", true);
            t.check_lit(&rp, "", "SavePassword", false);
            t.button("General_Login", BLUE);
            // built from its text: no key term
            let l = t.l("Options_CreateAnAccount");
            t.push(Kind::Button { colour: BLUE }, l, vec![]);
        }
    }
    adv_sub!("Options_Graphics_Language", &[]);
    let langs = [
        ("English", "en"),
        ("中文(简体)", "zh-CHS"),
        ("中文(繁體)", "zh-CHT"),
        ("日本語", "ja"),
        ("한국어", "ko"),
        ("Česky", "cs"),
        ("Dansk", "da"),
        ("Deutsch", "de"),
        ("Esperanto", "eo"),
        ("Español", "es"),
        ("Français", "fr"),
        ("Български", "bg"),
        ("Ελληνικά", "el"),
        ("Suomi", "fi"),
        ("עברית", "he"),
        ("Hrvatski", "hr"),
        ("Bahasa Indonesia", "id"),
        ("Italiano", "it"),
        ("Magyar", "hu"),
        ("Mongɣol kele", "mn"),
        ("Bahasa Malaysia", "ms-MY"),
        ("Nederlands", "nl"),
        ("Norsk", "no"),
        ("latviešu valoda", "lv"),
        ("Polski", "pl"),
        ("Português (Brasil)", "br"),
        ("Português (Portugal)", "pt"),
        ("Română (Romanian)", "ro"),
        ("Русский", "ru"),
        ("Slovenčina", "sk"),
        ("Slovenščina", "sl"),
        ("Svenska", "sv"),
        ("ภาษาไทย", "th"),
        ("Türkçe", "tr"),
        ("Tiếng Việt", "vi-VN"),
        ("Українська", "uk-UA"),
    ];
    t.drop(
        "Options_Graphics_SelectLanguage",
        "Language",
        "en",
        langs.iter().map(|&(a, b)| (a.into(), b.into())).collect(),
    );
    if let Some(Kind::Drop { reset, .. }) = t.items.last_mut().map(|i| &mut i.kind) {
        *reset = false
    }
    // on by default for Chinese, Japanese and Korean
    t.check(
        "Option_Graphics_ShowUnicode",
        "ShowUnicode",
        matches!(cfg.str("Language"), Some("zh" | "ja" | "ko")),
    );
    t.check(
        "Options_Language_Font_Override",
        "AlternativeChatFont",
        false,
    );
    t.sub("Options_Updates", &[], false);
    t.label(t.l("CommonUpdater_Updated"), WHITE, false);
    let o = t.opts(&[
        ("Options_ReleaseStrategy_Stable", "Stable40"),
        ("Options_ReleaseStrategy_CuttingEdge", "CuttingEdge"),
    ]);
    t.drop("Options_ReleaseStream", "_ReleaseStream", "Stable40", o);
    t.button("Options_OpenOsuFolder", BLUE);

    t.section("Options_TabGraphics", 0xf108, "desktop");
    t.sub("Options_Graphics_Renderer", &[], false);
    let o = vec![
        (t.l("Options_Graphics_FrameLimiter_VSync"), "VSync".into()),
        ("Power Saving".into(), "PowerSaving".into()),
        ("Optimal".into(), "Optimal".into()),
        (
            t.l("Options_Graphics_FrameLimiter_UnlimGreen"),
            "Unlimited".into(),
        ),
    ];
    t.drop("Options_Graphics_FrameLimiter", "FrameSync", "Optimal", o);
    t.label(
        LIMITER_WARNING.into(),
        YELLOW,
        cfg.str("FrameSync") != Some("Unlimited"),
    );
    t.check("Options_Graphics_FpsCounter", "FpsCounter", false);
    t.check("Options_CompatibilityMode", "CompatibilityContext", false);
    t.label(t.l("Options_CompatibilityModeWarning"), YELLOW, true);
    t.check("Options_ReduceDroppedFrames", "ForceFrameFlush", false);
    t.check(
        "Options_DetectPerformanceIssues",
        "DetectPerformanceIssues",
        true,
    );
    // osmium's own (lazer's threading mode): gameplay's draw lists on their own thread, or on the main thread; read when a play starts
    if crate::extras::enabled() {
        t.drop(
            "Threading mode:",
            "ThreadingMode",
            "MultiThreaded",
            vec![
                ("Single thread".into(), "SingleThread".into()),
                ("Multi-threaded".into(), "MultiThreaded".into()),
            ],
        );
        t.star()
    }
    adv_sub!("Options_Graphics_ScreenResolution", &[]);
    t.drop_late("Options_Graphics_SelectResolution", "", "", vec![]);
    t.check("Options_Graphics_Fullscreen", "Fullscreen", true);
    t.label(t.l("Options_FullscreenLatencyWarning"), YELLOW, true);
    t.check_lit(
        "Minimise on alt-tab during fullscreen",
        "",
        "MinimiseOnAltTabFullscreen",
        true,
    );
    let tip = t.l("Options_Graphics_Letterboxing_Tooltip");
    t.check_lit("Render at native resolution", &tip, "Letterboxing", true);
    let letterbox = cfg.bool("Letterboxing", cfg.bool("Fullscreen", true));
    for (l, k) in [
        ("Options_Graphics_LetterboxPositionX", "LetterboxPositionX"),
        ("Options_Graphics_LetterboxPositionY", "LetterboxPositionY"),
    ] {
        t.slider(l, k, 0.0, -100.0, 100.0, true, false, "%");
        let it = t.items.last_mut().unwrap();
        it.hidden = !letterbox;
        it.terms.extend(["letterboxing".into(), "offset".into()]);
    }
    t.sub("Options_Graphics_Detail", &[], false);
    t.check("Options_Graphics_Snaking", "SnakingSliders", true);
    // osmium's own: slider bodies shrink behind the ball on their last pass
    if crate::extras::enabled() {
        t.check_lit(
            "Snaking out sliders",
            "Sliders gradually snake in behind the slider ball on its last pass.",
            "SnakingOutSliders",
            false,
        );
        t.star()
    }
    for (l, k, d) in [
        ("Options_Graphics_Video", "Video", true),
        ("Options_Graphics_Storyboards", "ShowStoryboard", true),
        ("Options_Graphics_Combo", "ComboBurst", false),
        ("Options_Graphics_HitLighting", "HitLighting", true),
        ("Options_Graphics_Shader", "Shaders", false),
        ("Options_Graphics_Softening", "BloomSoftening", false),
    ] {
        t.check(l, k, d)
    }
    let o = t.opts(&[
        ("Options_Graphics_Screenshot1", "Png"),
        ("Options_Graphics_Screenshot2", "Jpg"),
    ]);
    t.drop("Options_Graphics_Screenshot", "ScreenshotFormat", "Jpg", o);
    t.sub("Options_Graphics_Menu", &[], false);
    for (l, k, d) in [
        ("Options_Menu_Snow", "MenuSnow", false),
        ("Options_Menu_Parallax", "MenuParallax", true),
        ("Options_Menu_ShowTips", "ShowMenuTips", true),
        ("Options_Menu_Voice", "MenuVoice", true),
        ("Options_Menu_Music", "MenuMusic", true),
    ] {
        t.check(l, k, d)
    }
    let o = t.opts(&[
        ("Options_Seasonal1", "Sometimes"),
        ("Options_Seasonal2", "Never"),
        ("Options_Seasonal3", "Always"),
    ]);
    t.drop(
        "Options_SeasonalMenuBackgrounds",
        "SeasonalBackgrounds",
        "Sometimes",
        o,
    );
    t.sub("Options_SongSelect", &[], false);
    t.check(
        "Options_SongSelect_Thumbnails",
        "SongSelectThumbnails",
        true,
    );
    t.section("Options_TabGameplay", 0xf10c, "circle_o");
    t.sub("Options_General", &[], false);
    t.slider(
        "FunSpoiler_BackgroundDim",
        "DimLevel",
        80.0,
        0.0,
        100.0,
        true,
        true,
        "%",
    );
    t.check("Options_HateFun", "IHateHavingFun", false);
    t.check_lit(
        "Show leaderboard during gameplay",
        "Affects both solo and multiplayer.",
        "ScoreboardVisible",
        true,
    );
    let o = t.opts(&[
        ("Options_Graphics_Progress1", "Pie"),
        ("Options_Graphics_Progress2", "TopRight"),
        ("Options_Graphics_Progress3", "BottomRight"),
        ("Options_Graphics_Progress4", "Bottom"),
    ]);
    t.drop("Options_Graphics_Progress", "ProgressBarType", "Pie", o);
    let o = t.opts(&[
        ("Options_Graphics_Meter0", "None"),
        ("General_Colour", "Colour"),
        ("Options_Graphics_Meter2", "Error"),
    ]);
    t.drop("Options_TabSkin_ScoreMeter", "ScoreMeter", "Error", o);
    t.slider(
        "Options_ScoreMeterScale",
        "ScoreMeterScale",
        1.0,
        0.5,
        5.0,
        false,
        true,
        "x",
    );
    for (l, k, d) in [
        ("Options_KeyOverlay", "KeyOverlay", false),
        (
            "Options_Gameplay_Hidden_Approach",
            "HiddenShowFirstApproach",
            true,
        ),
        (
            "Options_ScaleManiaSpeedWithBPM",
            "ManiaSpeedBPMScale",
            false,
        ),
        (
            "Options_UsePerBeatmapManiaSpeed",
            "UsePerBeatmapManiaSpeed",
            false,
        ),
    ] {
        t.check(l, k, d)
    }
    t.sub("Options_SongSelect", &["difficulty"], false);
    let stars = format!(" {}", t.l("Options_Gameplay_Stars"));
    t.slider(
        "Options_Gameplay_MinimumStars",
        "DisplayStarsMinimum",
        0.0,
        0.0,
        10.0,
        false,
        false,
        &stars,
    );
    t.slider(
        "Options_Gameplay_MaximumStars",
        "DisplayStarsMaximum",
        10.0,
        0.0,
        10.0,
        false,
        false,
        "",
    );
    // osmium's own: osu!(lazer)'s song select plays the song at the speed mods' speed
    if crate::extras::enabled() {
        t.check_lit("Preview speed mods", "Plays the song at the speed of Half Time, Double Time or Nightcore when you select them.", "PreviewSpeedMods", true);
        t.star()
    }

    t.section("Options_TabAudio", 0xf026, "volume_off");
    t.sub("Options_Audio_Device", &[], false);
    t.drop_late(
        "Options_Audio_AudioDevice",
        "AudioDevice",
        "",
        vec![(t.l("General_Default"), String::new())],
    );
    t.check_lit(
        "Audio compatibility mode",
        "Use legacy audio engine (higher latency but more compatible)",
        "AudioCompatibility",
        false,
    );
    t.sub("Options_Audio_Volume", &[], false);
    t.slider(
        "Options_Audio_Master",
        "VolumeUniversal",
        100.0,
        0.0,
        100.0,
        true,
        true,
        "%",
    );
    // osmium's own (osu!(lazer)'s option): the volume while the window is inactive
    if crate::extras::enabled() {
        t.slider(
            "Master (window inactive):",
            "VolumeInactive",
            25.0,
            0.0,
            100.0,
            true,
            true,
            "%",
        );
        t.star()
    }
    t.slider(
        "Options_Audio_Music",
        "VolumeMusic",
        80.0,
        0.0,
        100.0,
        true,
        true,
        "%",
    );
    t.slider(
        "Options_Audio_Effect",
        "VolumeEffect",
        80.0,
        0.0,
        100.0,
        true,
        true,
        "%",
    );
    t.check("FunSpoiler_Hitsounds", "IgnoreBeatmapSamples", false);
    adv_sub!("Options_Audio_Offset", &[]);
    t.slider(
        "OptionsOffsetWizard_UniversalOffset",
        "Offset",
        0.0,
        -300.0,
        300.0,
        true,
        true,
        "ms",
    );
    t.button("Options_Audio_OffsetWizard", BLUE);

    t.section("Options_TabSkin", 0xf1fc, "fa_paint_brush");
    t.sub("Options_Skin", &[], false);
    t.push(Kind::SkinPreview, String::new(), vec![]);
    t.drop_late(
        "Options_SkinSelect",
        "Skin",
        "Default",
        skins.iter().map(|s| (s.clone(), s.clone())).collect(),
    );
    t.button("Options_SkinPreview", PINK);
    t.button("Options_OpenSkinFolder", BLUE);
    t.button("OptionsSkin_ExportAsOsk", BLUE);
    let n = t.items.len();
    for i in n - 3..n {
        adv.push(i)
    }
    for (l, k, d) in [
        (
            "Options_TabSkin_IgnoreBeatmapSkins",
            "IgnoreBeatmapSkins",
            false,
        ),
        ("Options_UseSkinSamples", "SkinSamples", true),
        ("Options_UseTaikoSkin", "UseTaikoSkin", false),
        ("Options_UseSkinCursor", "UseSkinCursor", false),
    ] {
        t.check(l, k, d)
    }
    t.slider(
        "Options_CursorSize",
        "CursorSize",
        1.0,
        0.1,
        2.0,
        false,
        true,
        "x",
    );
    t.check(
        "Options_AutomaticCursorSizing",
        "AutomaticCursorSizing",
        false,
    );
    // osmium's own: the cursor trail can be turned off (stable always draws the skin's)
    if crate::extras::enabled() {
        t.check_lit(
            "Cursor trail",
            "Shows the trail that follows the cursor.",
            "CursorTrail",
            true,
        );
        t.star()
    }
    t.check(
        "Options_ComboColourSliderBall",
        "ComboColourSliderBall",
        true,
    );

    t.section("Options_TabInput", 0xf11b, "gamepad");
    t.sub("Options_Input_Mouse", &[], false);
    t.slider(
        "Options_Input_MouseSensitivity",
        "MouseSpeed",
        1.0,
        0.1,
        6.0,
        false,
        false,
        "x",
    );
    t.check("Options_Input_RawInput", "RawInput", false);
    t.check(
        "Options_Input_AbsoluteToOsuWindow",
        "AbsoluteToOsuWindow",
        cfg.bool("RawInput", false),
    );
    let o = t.opts(&[
        ("General_Never", "Never"),
        ("Options_Input_ConfineMouse_Fullscreen", "Fullscreen"),
        ("General_Always", "Always"),
    ]);
    t.drop(
        "Options_Input_ConfineMouse",
        "ConfineMouse",
        "Fullscreen",
        o,
    );
    for (l, k) in [
        ("Options_Input_DisableWheel", "MouseDisableWheel"),
        ("Options_Input_DisableButtons", "MouseDisableButtons"),
        ("Options_Input_CursorRipples", "CursorRipple"),
    ] {
        t.check(l, k, false)
    }
    t.sub("Options_Input_Keyboard", &[], false);
    t.button("Options_Input_KeyBindings", BLUE);
    t.button("Options_OsuManiaLayout", BLUE);
    t.sub("Options_Input_Other", &[], false);
    t.check("Options_Input_Tablet", "Tablet", false);
    t.check("Options_Input_Wii", "Wiimote", false);

    t.section("Options_Editor", 0xf040, "pencil");
    t.sub("Options_General", &[], false);
    for (l, k, d) in [
        ("Options_Editor_Video", "EditorVideo", true),
        ("Options_Editor_DefaultSkin", "EditorDefaultSkin", false),
        (
            "Options_Editor_Snaking_Sliders",
            "EditorSnakingSliders",
            true,
        ),
        (
            "Options_Editor_Hit_Animations",
            "EditorHitAnimations",
            false,
        ),
        ("Options_Editor_Follow_Points", "EditorFollowPoints", true),
        ("Options_Editor_Stacking", "EditorStacking", true),
    ] {
        t.check(l, k, d)
    }

    if !offline {
        t.section("Options_TabOnline", 0xf0ac, "globe");
        t.sub("Options_Online_AlertsPrivacy", &[], false);
        for (l, k, d) in [
            ("Options_Online_ShowChatTicker", "Ticker", false),
            ("Options_Online_HideChat", "AutoChatHide", true),
            ("Options_Online_ChatHighlight", "ChatHighlightName", true),
            (
                "Options_ShowChatMessageNotifications",
                "ChatMessageNotification",
                true,
            ),
            (
                "Options_Online_ChatAudibleHighlight",
                "ChatAudibleHighlight",
                true,
            ),
            (
                "Options_Online_DisplayCityLocation",
                "DisplayCityLocation",
                false,
            ),
            ("Options_Online_ShowSpectators", "ShowSpectators", true),
            ("Options_Online_AutoNP", "AutoSendNowPlaying", true),
            (
                "Options_Online_PopupDuringGameplay",
                "PopupDuringGameplay",
                true,
            ),
            ("Options_Online_NotifyFriends", "NotifyFriends", true),
            (
                "Options_Online_AllowPublicInvites",
                "AllowPublicInvites",
                true,
            ),
        ] {
            t.check(l, k, d)
        }
        t.sub("Options_Online_Integration", &[], false);
        t.check_lit(
            "Discord Rich Presence",
            "Whether to provide rich presence to discord",
            "DiscordRichPresence",
            true,
        );
        for (l, k, d) in [
            ("Options_Online_YahooIntegration", "YahooIntegration", false),
            ("Options_Online_MsnIntegration", "MsnIntegration", false),
            (
                "Options_Online_AutomaticDownload",
                "AutomaticDownload",
                true,
            ),
            (
                "Options_Online_AutomaticDownloadNoVideo",
                "AutomaticDownloadNoVideo",
                false,
            ),
        ] {
            t.check(l, k, d)
        }
        t.sub("Options_Online_InGameChat", &[], false);
        for (l, k) in [
            ("Options_Online_ChatFilter", "ChatFilter"),
            ("Options_Online_ChatRemoveForeign", "ChatRemoveForeign"),
            ("Options_Online_LogPrivateMessages", "LogPrivateMessages"),
            ("Options_Online_BlockNonFriendPM", "BlockNonFriendPM"),
        ] {
            t.check(l, k, false)
        }
        t.field("Options_Online_ChatIgnoreList", 2);
        t.field("Options_Online_ChatHighlights", 3);
    }

    if crate::extras::addons::supported() {
        extras::addons_section(&mut t)
    }

    if crate::extras::enabled() {
        extras::special_section(&mut t, cfg, &skins)
    }

    t.section("Options_TabMaintenance", 0xf0ad, "wrench");
    adv.push(t.items.len() - 1);
    t.sub("Options_General", &[], false);
    for b in [
        "Options_DeleteAllUnrankedMaps",
        "Options_ForceFolderPermissions",
        "Options_MarkMapsPlayed",
        "Options_RunUpdater",
    ] {
        t.button(b, BLUE)
    }
    // stable shows its build here; the port shows its name, with the game build the install last ran below it
    let ver = if crate::extras::enabled() {
        format!(
            "based on {}",
            cfg.str("LastVersion").map_or_else(
                || format!("b{}", osm_assets::game_version()),
                str::to_string
            )
        )
    } else {
        format!("b{}", osm_assets::game_version())
    };
    let v = t.push(Kind::Version, ver, vec![]);
    t.items[v].terms = vec!["version".into()];
    let _ = adv; // advanced items only dim outside "expanded" mode, and the panel always opens expanded here (menu button / Ctrl+O)
    t.items
}

impl Options {
    /// `inst` = the install (cfg files, Localisation/, Skins/; the English labels are built in), `skin` = texture lookup, `res` = built-in resources (fonts).
    pub fn new(inst: &Path, skin: &SkinLookup, res: &[&Resources]) -> Self {
        let cfg = Cfg::load(inst);
        // osmium's own: without a server given at start-up, the account picked last time (the server its sign-in was saved for)
        if crate::extras::enabled()
            && crate::bancho::server().is_none()
            && !cfg!(any(test, target_os = "wasi"))
        {
            if let Some(Ok(s)) = cfg
                .str("CredentialEndpoint")
                .filter(|s| !s.is_empty())
                .map(crate::bancho::parse_server)
            {
                crate::bancho::set_server(Some(s))
            }
        }
        let english = osm_assets::loc::english();
        let tex = Self::tex_of(skin);
        let fonts = [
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
        let mut o = Self {
            items: vec![],
            binds: crate::bindings::Bindings::load(&cfg),
            clicked: None,
            cfg,
            loc: HashMap::new(),
            tex,
            preview: Preview::new(skin),
            fonts,
            text: HashMap::new(),
            title: Default::default(),
            open: false,
            first: true,
            nxui_move: (0.0, 0.0, 0.0),
            jump: None,
            login_only: false,
            w: 0.0,
            a: 0.0,
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            view: None,
            view_x: 0.0,
            side: 40.0,
            side_t: 300.0,
            search: String::new(),
            search_shake: f64::MIN,
            search_tilt: [0.0; 2],
            search_edit: TextEdit::default(),
            hover: None,
            bar: ([0.0; 2], [0.0; 2], f64::MIN),
            bar_fade: (f64::MIN, false),
            active: None,
            active_t: vec![],
            drag: None,
            drop: None,
            drop_hov: None,
            drop_close: None,
            pressed: None,
            pan: DragPan::default(),
            back: crate::back::BackButton::new(skin, res, false),
            beat: None,
            prev_left: false,
            last_t: 0.0,
            last_input: 0.0,
            last_move: 0.0,
            prev_mouse: (0.0, 0.0),
            other_mouse: (0.0, 0.0),
            inst: inst.to_path_buf(),
            english,
            lang: String::new(),
            lang_job: None,
            lang_gen: 0,
            gles: false,
            resolution: None,
            login: Login::Form,
            fields: Default::default(),
            focus: None,
            focus_at: 0.0,
            field_edit: TextEdit::default(),
            login_request: None,
            close_at: None,
            password: None,
            offline: crate::bancho::offline(),
            adding: false,
            account_pick: None,
            server_changed: false,
            notice: None,
        };
        o.load_credentials();
        o.apply_language("en");
        o.poll_language();
        // the language names need fallback fonts (CJK, Thai, Greek, Hebrew ...): found ahead of the dropdown's first opening
        let names = o.items.iter().find_map(|i| match &i.kind {
            Kind::Drop { key, opts, .. } if *key == "Language" => {
                Some(opts.iter().map(|(t, _)| t.clone()).collect())
            }
            _ => None,
        });
        if let (Some(names), Some(f)) = (names, o.fonts.get(&Face::Regular)) {
            crate::select::warm_fallback_fonts(f.clone(), names);
        }
        o
    }

    /// Follow the `Language` setting (run at startup and when the setting changes): empty / "unknown" = the system
    /// language (written back to the setting); a language whose `Localisation/<lang>.txt` is missing is downloaded first (English meanwhile).
    /// shortcut: stable also re-downloads when the game version changed since the last download, and retries with the system language when
    /// a download fails; here a failed download just stays English.
    fn poll_language(&mut self) {
        let want = match self.cfg.str("Language") {
            Some(l) if !l.is_empty() && l != "unknown" => l.to_string(),
            _ => {
                let l = osm_assets::loc::system_language();
                self.cfg.set("Language", l.clone());
                l
            }
        };
        if let Some((_, job)) = &self.lang_job {
            if !job.is_finished() {
                return;
            }
            let (l, job) = self.lang_job.take().unwrap();
            let _ = job.join();
            if l == want {
                return self.apply_language(&l);
            }
        }
        if want == self.lang {
            return;
        }
        if want != "en" && !osm_assets::loc::file(&self.inst, &want).exists() {
            let (inst, l) = (self.inst.clone(), want.clone());
            self.lang_job = Some((
                want,
                std::thread::spawn(move || osm_assets::loc::download(&inst, &l)),
            ));
            return;
        }
        self.apply_language(&want)
    }

    /// Switch the labels to `lang` (English when its file is missing) and rebuild the tree.
    fn apply_language(&mut self, lang: &str) {
        // (the overlay's group is rebuilt with the rest)
        self.close_view(self.last_t);
        let mut table = osm_assets::loc::localised(&self.english, &self.inst, lang)
            .unwrap_or_else(|| self.english.clone());
        // osmium's own strings (add-ons can replace them too), then add-ons' over the game's
        table.push((
            crate::extras::intro_triangles::TEXT_KEY.into(),
            crate::extras::intro_triangles::TEXT.into(),
        ));
        crate::extras::addons::strings(lang, &mut table);
        let l = |k: &str| {
            table
                .iter()
                .find(|e| e.0 == k)
                .map_or_else(|| k.to_string(), |e| e.1.clone())
        };
        self.title = [
            l("Options_Options"),
            l("Options_HeaderBlurb"),
            l("SongSelection_TypeToBegin"),
        ];
        let accounts = self.accounts();
        self.items = tree(
            &table,
            &self.cfg,
            self.skins(),
            &self.login,
            self.offline,
            accounts,
            self.adding,
        );
        self.focus = None;
        self.active_t = vec![f64::MIN; self.items.len()];
        (
            self.hover,
            self.drop,
            self.drop_hov,
            self.drop_close,
            self.drag,
            self.pressed,
        ) = (None, None, None, None, None, None);
        self.loc = table
            .into_iter()
            .map(|(k, v)| (k, v.replace("\\n", "\n")))
            .collect();
        self.lang = lang.to_string();
        *crate::select::LANGUAGE.write().unwrap() = self.lang.clone();
        self.lang_gen += 1;
    }

    /// The installed skins, "Default" first.
    pub fn skins(&self) -> Vec<String> {
        let mut skins: Vec<String> = std::fs::read_dir(self.inst.join("Skins"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| osm_assets::entry_is_dir(e))
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        skins.sort_by_key(|s| s.to_lowercase());
        skins.insert(0, "Default".into());
        skins
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Build the tree and strings again (add-ons were reloaded: their strings and controls changed).
    pub fn rebuild(&mut self) {
        let l = self.lang.clone();
        self.apply_language(&l)
    }

    /// stable's saved sign-in at start-up: the password (only an MD5 saved by osmium is readable; stable's encrypted one counts as
    /// none). When they were saved for another server (cfg CredentialEndpoint), the ones last used on this server are taken from
    /// osmium's per-server list (cfg ServerLogins), else none.
    fn load_credentials(&mut self) {
        self.password = self.cfg.str("Password").and_then(saved_md5);
        if self.cfg.str("SavePassword").is_none() {
            self.cfg.set(
                "SavePassword",
                if self.password.is_some() { "1" } else { "0" }.into(),
            )
        }
        let server = crate::bancho::server().unwrap_or("");
        if self.cfg.str("CredentialEndpoint").unwrap_or("") != server {
            // (the account used last on it)
            let saved = self
                .server_logins()
                .into_iter()
                .rev()
                .find(|l| l.0 == server && crate::extras::enabled());
            self.password = saved.as_ref().and_then(|l| saved_md5(&l.2));
            self.cfg
                .set("Username", saved.map(|l| l.1).unwrap_or_default());
        }
        self.load_fields();
        self.sync_offline_name();
    }

    /// A notification asked for since the last call.
    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    /// Offline, the user panel shows the cfg Username.
    fn sync_offline_name(&self) {
        if self.offline {
            *crate::bancho::OFFLINE_NAME.write().unwrap() =
                self.cfg.str("Username").unwrap_or("").to_string()
        }
    }

    /// The boxes show their settings.
    fn load_fields(&mut self) {
        for (f, k) in FIELD_KEYS.iter().enumerate() {
            if let Some(k) = k {
                self.fields[f] = self.cfg.str(k).unwrap_or("").to_string()
            }
        }
    }

    /// stable's `GameBase.HasLogin`: a username and a password.
    pub fn has_login(&self) -> bool {
        !self.offline
            && self.password.is_some()
            && self.cfg.str("Username").is_some_and(|u| !u.is_empty())
    }

    /// The sign-in asked for in the panel since the last call: (username, password MD5).
    pub fn take_login(&mut self) -> Option<(String, String)> {
        self.login_request.take()
    }

    /// Show the sign-in section as `l` (the list is rebuilt, from the top, when it changes; stable's `ReloadElements`).
    pub fn set_login(&mut self, l: Login) {
        if self.login == l {
            return;
        }
        self.login = l;
        // an account joins the Accounts list once signed in
        if matches!(self.login, Login::SignedIn(_)) {
            self.adding = false;
            self.remember_current()
        }
        self.load_fields();
        let lang = self.lang.clone();
        self.apply_language(&lang);
        self.scroll.pos = 0.0;
        // the spinner's animation starts now
        let t = self.last_t;
        for it in &mut self.items {
            if matches!(it.kind, Kind::Spinner { .. }) {
                it.t_click = t
            }
        }
    }

    /// Signed in: the login-only panel closes 500 ms later.
    pub fn login_done(&mut self, now: f64) {
        if self.login_only {
            self.close_at = Some(now + 500.0)
        }
    }

    /// The sign-in failed: the password box gets the focus.
    pub fn focus_password(&mut self, now: f64) {
        if self.open && self.login == Login::Form {
            self.focus_field(Some(1), now, &mut vec![])
        }
    }

    /// Sign out (stable's `PerformLogout`): no username or password.
    pub fn logout(&mut self) {
        let (server, user) = (
            crate::bancho::server().unwrap_or(""),
            self.cfg.str("Username").unwrap_or("").to_string(),
        );
        self.cfg.set("Username", String::new());
        self.password = None;
        self.fields[..2].iter_mut().for_each(String::clear);
        // osmium's Accounts list: the account leaves it, and the form is "Add account..." again with its server filled in
        if accounts_on() && !server.is_empty() {
            let logins = self
                .server_logins()
                .into_iter()
                .filter(|l| !(l.0 == server && l.1.eq_ignore_ascii_case(&user)))
                .collect();
            self.set_server_logins(logins);
            self.start_adding(server);
        }
    }

    /// The sign-in boxes' login.
    fn perform_login(&mut self) {
        // adding an account: its server first (never the official one: the form is greyed out then)
        if self.adding {
            if !self.use_typed_server() {
                return;
            }
        }
        // offline: the typed name is the player's (empty: Guest again), and the sign-in panel closes
        else if self.offline {
            let name = self.fields[0].trim().to_string();
            (self.fields[0], self.focus) = (name.clone(), None);
            self.cfg.set("Username", name);
            self.sync_offline_name();
            if self.login_only {
                self.close_at = Some(self.last_t)
            }
            return;
        }
        let [user, pass] = [self.fields[0].clone(), self.fields[1].clone()];
        self.login_with(user, pass)
    }

    /// stable's `PerformLogin`: both filled in → the username is set (and shown in its box), the password kept as its MD5 and its box emptied.
    pub fn login_with(&mut self, user: String, pass: String) {
        if user.is_empty() || pass.is_empty() {
            return;
        }
        self.fields[0] = user.clone();
        let hash = crate::bancho::md5_hex(pass.as_bytes());
        self.cfg.set("Username", user.clone());
        self.password = Some(hash.clone());
        self.fields[1].clear();
        self.login_request = Some((user, hash));
    }

    fn focus_field(&mut self, f: Option<usize>, now: f64, sounds: &mut Vec<(&'static str, f32)>) {
        if self.focus == f {
            return;
        }
        // leaving a box commits it to its setting (stable's OptionTextbox)
        // (not an account being added's username: there is no server yet, and the setting is the offline name)
        if let Some(k) = self
            .focus
            .and_then(|f| FIELD_KEYS[f])
            .filter(|_| !(self.adding && self.focus == Some(0)))
        {
            let v = self.fields[self.focus.unwrap()].clone();
            self.cfg.set(k, v);
            self.sync_offline_name()
        }
        if self.focus.is_some() {
            sounds.push(("key-confirm", 1.0))
        }
        (self.focus, self.focus_at, self.field_edit) = (f, now, TextEdit::default());
    }
    /// The resolution list's rows (text, "WxH" value, or `DROP_HEADER`) and the selected value.
    pub fn set_resolutions(&mut self, opts: Vec<(String, String)>, current: String) {
        if let Some(Kind::Drop { opts: o, def, .. }) = self
            .items
            .iter_mut()
            .map(|i| &mut i.kind)
            .find(|k| matches!(k, Kind::Drop { key: "", .. }))
        {
            (*o, *def) = (opts, current)
        }
    }
    /// The audio device list: "Default" (the system's) then each output device by name.
    /// Grey out the settings `keys` (cfg keys): ones this device can't use. Stable's disabled look: every part of the control tinted
    /// grey, clicks ignored.
    pub fn set_unavailable(&mut self, keys: &[&str]) {
        for it in &mut self.items {
            if let Kind::Check { key, .. } | Kind::Slider { key, .. } | Kind::Drop { key, .. } =
                &it.kind
            {
                it.off = !key.is_empty() && keys.contains(key)
            }
        }
    }

    pub fn set_audio_devices(&mut self, names: Vec<String>) {
        if let Some(Kind::Drop { opts, .. }) =
            self.items.iter_mut().map(|i| &mut i.kind).find(|k| {
                matches!(
                    k,
                    Kind::Drop {
                        key: "AudioDevice",
                        ..
                    }
                )
            })
        {
            opts.truncate(1);
            opts.extend(names.into_iter().map(|n| (n.clone(), n)));
        }
    }
    /// The "WxH" picked from the resolution list since the last call.
    pub fn take_resolution(&mut self) -> Option<String> {
        self.resolution.take()
    }

    /// A skin was imported: the skin list is read again.
    pub fn refresh_skins(&mut self) {
        let l = self.lang.clone();
        self.apply_language(&l)
    }
    /// After an `.osk` import: open the panel and scroll to the Skin subsection.
    pub fn show_skin_section(&mut self, now: f64) {
        self.set_open(true, now);
        self.close_view(now);
        self.jump = Some(Jump::Skin)
    }
    /// Opened at Gameplay > Song Select (the star rating filter): the song select's filter warning, clicked.
    pub fn show_song_select_section(&mut self, now: f64) {
        self.set_open(true, now);
        self.close_view(now);
        self.jump = Some(Jump::SongSelect)
    }

    /// Open the add-on settings overlay on the group `sub`: it takes the input and scrolls on its own until closed.
    fn open_view(&mut self, sub: usize, now: f64) {
        self.forget_pointer(now);
        let main = std::mem::replace(
            &mut self.scroll,
            Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
        );
        self.view = Some(View {
            sub,
            at: now,
            main_scroll: main,
        });
    }

    fn close_view(&mut self, now: f64) {
        let Some(v) = self.view.take() else { return };
        self.forget_pointer(now);
        self.scroll = v.main_scroll;
    }

    /// Between the panel and the overlay: no open list, press, drag or hover carries over.
    fn forget_pointer(&mut self, now: f64) {
        self.close_drop(now);
        (self.drop_close, self.drag, self.pan, self.pressed) =
            (None, None, DragPan::default(), None);
        if let Some(j) = self.hover.take() {
            self.items[j].t_hover = None
        }
        self.bar_fade = (f64::MIN, false);
    }

    /// A control of the open overlay.
    fn in_view(&self, j: usize) -> bool {
        self.view
            .as_ref()
            .is_some_and(|v| self.items[j].parent == Some(v.sub))
    }

    /// The x range (virtual) that takes the pointer: the overlay's box while it is open, else the column right of the sidebar.
    fn pointer_area(&self) -> (f32, f32) {
        if self.view.is_some() {
            (40.0 + self.view_x, 40.0 + self.view_x + COL)
        } else {
            (self.side, 40.0 + self.w)
        }
    }

    /// The skin changed (stable's skin-changed event): the preview shows the new skin's sprites.
    pub fn reskin(&mut self, skin: &SkinLookup) {
        self.tex = Self::tex_of(skin);
        self.preview.load(skin);
        self.preview.show(self.last_t)
    }
    fn tex_of(skin: &SkinLookup) -> Option<Tex> {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        Some(Tex {
            full: get("circle-full")?,
            empty: get("circle-empty")?,
            b_left: get("button-left")?,
            b_mid: get("button-middle")?,
            b_right: get("button-right")?,
            spinner: get("beatmapimport-spinner"),
        })
    }
    /// The button clicked since the last call, by its label key lowercased (e.g. `options_input_keybindings`).
    pub fn take_clicked(&mut self) -> Option<String> {
        self.clicked.take()
    }

    /// Open the panel as the user does (Options button, Ctrl+O): the full panel.
    pub fn open(&mut self, now: f64) {
        self.set_login_only(false);
        self.set_open(true, now)
    }

    /// Open it for signing in only (stable's `ShowLogin` after the intro, when signed out); not when it is already open.
    /// The username box gets the focus when empty, else the password box.
    pub fn open_login(&mut self, now: f64) {
        if self.open {
            return;
        }
        self.set_login_only(true);
        self.set_open(true, now);
        if self.login == Login::Form {
            let f = if self.adding {
                4
            } else if self.offline || self.fields[0].is_empty() {
                0
            } else {
                1
            };
            self.focus_field(Some(f), now, &mut vec![])
        }
    }

    /// Switching the mode rebuilds the list from the top.
    fn set_login_only(&mut self, on: bool) {
        if self.login_only != on {
            self.login_only = on;
            self.search.clear();
            self.scroll.pos = 0.0;
            self.scroll.vel = 0.0
        }
    }

    /// Open or close; the first open scrolls in from −100 (decay 0.5).
    pub fn set_open(&mut self, open: bool, now: f64) {
        if open == self.open {
            return;
        }
        self.open = open;
        self.last_input = now;
        self.nxui_move = (now, self.w, self.a);
        // (stable's first open scrolls the list in from above; NXUI opens it where it rests like every other time)
        if open && std::mem::take(&mut self.first) && !crate::extras::nxui::on() {
            self.scroll.go(-100.0, 0.5)
        }
        if !open {
            self.close_view(now);
            self.close_drop(now);
            self.drag = None;
            self.pan = DragPan::default();
            self.pressed = None;
            self.focus_field(None, now, &mut vec![])
        }
    }

    /// Rendered text (white coverage) for `face` at stable text size `size` (pt = size·H/768, px = pt·4/3; Aller Light below 20 pt falls back to Aller),
    /// word-wrapped to `wrap` virtual units.
    fn text(
        &mut self,
        face: Face,
        s: &str,
        size: f32,
        h: f32,
        wrap: Option<f32>,
    ) -> Option<Arc<Image>> {
        let pt = size * h / 768.0;
        let face = if face == Face::Light && pt < 20.0 {
            Face::Regular
        } else {
            face
        };
        let key = (
            face,
            s.to_string(),
            (pt * 16.0) as u32,
            wrap.map_or(0, |w| w as u32),
        );
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let font = self.fonts.get(&face)?;
        let img = Arc::new(wrapped_text(
            font,
            s,
            pt * 4.0 / 3.0,
            wrap.map(|w| w * h / 480.0),
        )?);
        self.text.insert(key, img.clone());
        Some(img)
    }

    /// size of a text in virtual units
    fn tsize(&mut self, face: Face, s: &str, size: f32, h: f32, wrap: Option<f32>) -> (f32, f32) {
        let r = h / 480.0;
        self.text(face, s, size, h, wrap)
            .map_or((0.0, size * 1.1), |i| (i.w as f32 / r, i.h as f32 / r))
    }

    /// slider value shown (the pending drag value of a non-live slider, else the setting)
    fn value(&self, i: usize) -> f64 {
        match &self.items[i].kind {
            Kind::Slider {
                key, def, min, max, ..
            } => self.items[i]
                .pending
                .unwrap_or_else(|| self.cfg.num(key, *def))
                .clamp(*min, *max),
            _ => 0.0,
        }
    }

    /// English text of an `OsuString` key (the key itself when missing)
    pub fn l(&self, k: &str) -> String {
        self.loc.get(k).cloned().unwrap_or_else(|| k.to_string())
    }

    /// Tooltip of the hovered row (the panel puts the row's tooltip on its background sprite). Sliders show their value as stable
    /// formats it ("0" for int settings, else "0.##") plus the suffix.
    /// the whole English `OsuString` table
    pub fn strings(&self) -> &HashMap<String, String> {
        &self.loc
    }
    /// Write the settings back to the install's cfg files (stable saves on exit), with the sign-in: the server it is for and, when
    /// remembered, the password.
    pub fn save(&mut self) -> std::io::Result<()> {
        let server = crate::bancho::server().unwrap_or("");
        self.cfg.set("CredentialEndpoint", server.into());
        // shortcut: the password's MD5 is saved as is (stable encrypts it for the Windows user); stable reads it as no password
        let pw = self
            .password
            .clone()
            .filter(|_| self.cfg.bool("SavePassword", false))
            .unwrap_or_default();
        self.remember_current();
        self.cfg.set("Password", pw);
        self.cfg.save(
            [
                "ConfigManager_OsuConfigurationFor0",
                "ConfigManager_LastUpdatedOn0",
                "ConfigManager_DoNotShare",
                "ConfigManager_DoNotShare2",
            ]
            .map(|k| self.l(k)),
        )
    }

    /// English string `key` from osu!.exe (`OsuString` name)
    pub fn loc(&self, key: &str) -> Option<&str> {
        self.loc.get(key).map(String::as_str)
    }

    pub fn tooltip(&self) -> Option<String> {
        let j = self.hover.filter(|_| self.open)?;
        let tip = &self.items[j].tip;
        if tip.is_empty() {
            return None;
        }
        match self.items[j].kind {
            Kind::Check { .. } => Some(tip.clone()),
            // + 0.0 turns -0 into 0 (.NET 3.5 prints "0")
            Kind::Slider {
                key: "RenderDim", ..
            } if self.value(j) < 0.0 => Some("Game setting".into()),
            Kind::Slider { int: true, .. } => Some(format!("{}{tip}", self.value(j).round() + 0.0)),
            Kind::Slider { .. } => {
                let v = format!("{:.2}", (self.value(j) * 100.0).round() / 100.0 + 0.0);
                Some(format!(
                    "{}{tip}",
                    v.trim_end_matches('0').trim_end_matches('.')
                ))
            }
            _ => None,
        }
    }

    fn is_default(&self, i: usize) -> bool {
        match &self.items[i].kind {
            Kind::Check { key, def } => self.cfg.bool(key, *def) == *def,
            Kind::Slider { key, def, .. } => (self.cfg.num(key, *def) - def).abs() < 1e-9,
            Kind::Drop {
                key, def, reset, ..
            } => !reset || key.is_empty() || self.cfg.str(key).unwrap_or(def) == def,
            _ => true,
        }
    }

    /// click on the orange strip: back to the default
    fn reset(&mut self, i: usize) {
        let v = match &self.items[i].kind {
            Kind::Check { key, def } => Some((
                *key,
                if *def {
                    "1".to_string()
                } else {
                    "0".to_string()
                },
            )),
            Kind::Slider { key, def, .. } => Some((*key, def.to_string())),
            Kind::Drop { key, def, .. } if !key.is_empty() => Some((*key, def.clone())),
            _ => None,
        };
        if let Some((k, v)) = v {
            self.cfg.set(k, v)
        }
    }

    fn ancestor(&self, mut j: usize, i: usize) -> bool {
        while let Some(p) = self.items[j].parent {
            if p == i {
                return true;
            }
            j = p
        }
        false
    }

    /// Input that went to a dialog over the panel (mouse at `mouse`, `any`: a button, key, wheel or typing): the 30 s idle close
    /// counts all of the game's input (stable's `GameBase.IdleTime`), not just the panel's.
    pub fn other_input(&mut self, now: f64, mouse: (f32, f32), any: bool) {
        if any || mouse != self.other_mouse {
            self.last_input = now
        }
        self.other_mouse = mouse;
    }

    /// Search filter and positions. y starts at 140; headers at x 10, the rest at 20; sub-sections add 20 before; each item adds h + 10.
    fn layout(&mut self, h: f32) {
        let q = self.search.to_lowercase();
        let n = self.items.len();
        // login-only: the General header and its Sign In subsection (everything up to the "create an account" button)
        let login_end = self
            .items
            .iter()
            .skip(2)
            .position(|it| matches!(it.kind, Kind::Section { .. } | Kind::Sub))
            .map_or(0, |i| i + 1);
        let matches: Vec<bool> = (0..n)
            .map(|i| {
                !self.items[i].hidden
                    && (!self.login_only || i <= login_end)
                    && (q.is_empty() || self.items[i].terms.iter().any(|t| t.contains(&q)))
            })
            .collect();
        let mut show = vec![false; n];
        for i in 0..n {
            if !matches[i] {
                continue;
            }
            show[i] = true;
            let mut p = self.items[i].parent;
            while let Some(j) = p {
                show[j] = true;
                p = self.items[j].parent
            }
            // a matching header brings its whole subtree
            if matches!(self.items[i].kind, Kind::Section { .. } | Kind::Sub) {
                for j in i + 1..n {
                    if self.ancestor(j, i)
                        && !self.items[j].hidden
                        && (!self.login_only || j <= login_end)
                    {
                        show[j] = true
                    }
                }
            }
        }
        // nothing matches: stable shakes the box and drops the last character
        if !q.is_empty() && !show.iter().any(|&s| s) {
            // each sprite gets rotation NextSingle(−0.5, 0.5) and turns back to 0 over 500 ms
            self.search_tilt = [0, 1].map(|_| osm_beatmap::random::shared().next_single(-0.5, 0.5));
            self.search.pop();
            self.search_shake = self.last_t;
            return self.layout(h);
        }
        let mut y = 140.0;
        let mut bottom = 0.0f32;
        for i in 0..n {
            if !show[i] {
                self.items[i].h = -1.0;
                continue;
            }
            let header = matches!(
                self.items[i].kind,
                Kind::Section { .. } | Kind::Sub | Kind::Version
            );
            if matches!(self.items[i].kind, Kind::Sub) {
                y += 20.0
            }
            let ih = self.item_h(i, h);
            let it = &mut self.items[i];
            (it.x, it.y, it.h) = (if header { 10.0 } else { 20.0 }, y, ih);
            // an open list only extends the scrollable height, it overlaps the rows below
            if let (Kind::Drop { opts, .. }, Some((d, _))) = (&it.kind, self.drop) {
                if d == i {
                    bottom = bottom.max(y + 16.5 * (opts.len() as f32 + 1.0))
                }
            }
            y += ih + 10.0;
        }
        let max = (y.max(bottom) + 100.0 - 480.0).max(0.0);
        let Some(v) = &mut self.view else {
            self.scroll.max = max;
            return;
        };
        v.main_scroll.max = max;
        // the overlay's controls, under its 100-unit title, at the column's x offsets moved onto the overlay's box
        let sub = v.sub;
        let (mut y, mut bottom) = (100.0, 0.0f32);
        for i in 0..n {
            if self.items[i].parent != Some(sub) {
                continue;
            }
            let ih = self.item_h(i, h);
            let it = &mut self.items[i];
            (it.x, it.y, it.h) = (20.0 + self.view_x, y, ih);
            if let (Kind::Drop { opts, .. }, Some((d, _))) = (&it.kind, self.drop) {
                if d == i {
                    bottom = bottom.max(y + 16.5 * (opts.len() as f32 + 1.0))
                }
            }
            y += ih + 10.0;
        }
        self.scroll.max = (y.max(bottom) + 100.0 - 480.0).max(0.0);
    }

    /// Item `i`'s height (virtual) at screen height `h`.
    fn item_h(&mut self, i: usize, h: f32) -> f32 {
        let label = self.items[i].label.clone();
        let lh = self.tsize(Face::Light, &label, 12.0, h, None).1;
        match &self.items[i].kind {
            Kind::Section { .. } => 10.0,
            Kind::Sub => 14.0,
            Kind::Check { .. } => {
                let w = self.check_wrap(i);
                self.tsize(Face::Light, &label, 12.0, h, Some(w)).1
            }
            Kind::Slider { .. } | Kind::Drop { .. } => lh,
            Kind::Button { .. } => 20.0,
            Kind::Label { .. } => self.tsize(Face::Light, &label, 12.0, h, Some(ELEM)).1,
            Kind::Field { .. } => lh + 5.0 + lh,
            Kind::Link => self.tsize(Face::Light, &label, 12.0, h, Some(ELEM)).1,
            Kind::Spinner { .. } => 30.0,
            // the label twice: it and the blank line under it
            // stable's: the build line (12 pt) 10 units below and above
            Kind::Version if !crate::extras::enabled() => {
                self.tsize(Face::Light, &label, 12.0, h, None).1 + 20.0
            }
            Kind::Version => {
                lh + 2.0 * self.tsize(Face::Light, &label, 9.0, h, None).1
                    + BUILD
                        .split('|')
                        .map(|l| self.tsize(Face::Light, l, 9.0, h, None).1)
                        .sum::<f32>()
                    + 10.0
            }
            Kind::SkinPreview => PREVIEW_H,
        }
    }

    /// A checkbox label's wrap width: an add-on row leaves room for its settings button.
    fn check_wrap(&self, i: usize) -> f32 {
        (if self.items[i].gear.is_some() {
            ELEM - 16.0 - GEAR_W
        } else {
            ELEM - 16.0
        }) - self.star_w(i)
    }

    /// Room the star before an osmium!-only option's label takes.
    fn star_w(&self, i: usize) -> f32 {
        if self.items[i].special {
            STAR_W
        } else {
            0.0
        }
    }

    /// The star before an osmium!-only option's label (`Item::special`), its top at `y`; returns the room it takes.
    #[allow(clippy::too_many_arguments)]
    fn draw_star(
        &mut self,
        cv: &mut Canvas,
        j: usize,
        x: f32,
        y: f32,
        a: f32,
        r: f32,
        h: f32,
    ) -> f32 {
        if !self.items[j].special {
            return 0.0;
        }
        if let Some(img) = self.text(Face::Awesome, "\u{f005}", 14.0, h, None) {
            self.put(cv, img, x, y - 1.0, 0.0, WHITE, a, r)
        }
        STAR_W
    }

    /// Whether virtual x `mx` is on item `j`'s settings button.

    fn on_gear(&self, j: usize, mx: f32) -> bool {
        self.items[j].gear.is_some() && mx >= 40.0 + self.items[j].x + ELEM - GEAR_W
    }

    /// slider bar start x and width (virtual)
    fn bar_geom(&mut self, j: usize, h: f32) -> (f32, f32) {
        let label = self.items[j].label.clone();
        let lw = self.tsize(Face::Light, &label, 12.0, h, None).0 + self.star_w(j);
        (
            40.0 + self.items[j].x + lw + 5.0,
            ELEM - lw - 5.0 - self.reset_w(j),
        )
    }

    /// dropdown box x, top (content coordinates), width
    fn drop_geom(&mut self, j: usize, h: f32) -> (f32, f32, f32) {
        let label = self.items[j].label.clone();
        let lw = self.tsize(Face::Light, &label, 12.0, h, None).0 + self.star_w(j);
        (
            40.0 + self.items[j].x + lw + 5.0,
            self.items[j].y,
            ELEM - lw - 5.0 - self.reset_w(j),
        )
    }

    /// Option `k` of `n` of the dropdown `d` at `now`: (offset below the header top, alpha), or None when not shown.
    /// Opening: every row starts on the header and moves to 16.5·(k+1) (rows 17 high overlap by 0.5) over (k > 0 ? 200 : 0) + k·stagger,
    /// easing 22 (OutCirc), stagger = clamp(round(100/n), 1, 10); fade 0 → 1 from k·stagger over 200 (easing 1).
    /// Closing: back to the header over 200 + 10k, easing 2 (in), FadeOut over 100 + 10k from the current alpha.
    fn drop_row(&self, d: usize, k: usize, n: usize, now: f64) -> Option<(f32, f32)> {
        match (self.drop, self.drop_close) {
            (Some((o, t)), _) if o == d => drop_row_motion(k, n, now - t, None),
            (_, Some((o, t, age))) if o == d => drop_row_motion(k, n, age, Some(now - t)),
            _ => None,
        }
    }

    /// option under virtual (mx, my) of the open dropdown
    fn drop_option_at(&mut self, d: usize, mx: f32, my: f32, now: f64, h: f32) -> Option<usize> {
        let (x0, y0, lw) = self.drop_geom(d, h);
        let Kind::Drop { opts, .. } = &self.items[d].kind else {
            return None;
        };
        let n = opts.len();
        if mx < x0 || mx > x0 + lw + 2.0 {
            return None;
        }
        // the later row (drawn on top) wins the 0.5 overlap
        (0..n).rev().find(|&k| {
            self.drop_row(d, k, n, now).is_some_and(|(oy, _)| {
                let ry = y0 - self.scroll.pos + oy;
                my >= ry && my < ry + 17.0
            })
        })
    }

    /// A press released within 10 units: what the pressed control does. `p0` = the press position (virtual).
    fn click(
        &mut self,
        p: Press,
        (mx, _): (f32, f32),
        now: f64,
        sounds: &mut Vec<(&'static str, f32)>,
    ) {
        let j = match p {
            Press::Option(k) => {
                if let Some((d, _)) = self.drop {
                    if let Kind::Drop { key, opts, .. } = &self.items[d].kind {
                        // a header row does nothing
                        if opts[k].1 == DROP_HEADER {
                            return;
                        }
                        if key.is_empty() {
                            self.resolution = Some(opts[k].1.clone())
                        } else if *key == ACCOUNT {
                            self.account_pick = Some(opts[k].1.clone())
                        } else {
                            let (k2, v) = (*key, opts[k].1.clone());
                            self.cfg.set(k2, v);
                            // (the intro track button comes and goes with the intro)
                            if k2 == "IntroSequence" {
                                self.close_drop(now);
                                self.rebuild()
                            }
                        }
                    }
                    sounds.push(("click-short-confirm", 1.0));
                    self.close_drop(now);
                }
                return;
            }
            Press::Row(j) if self.items[j].off => return,
            Press::Row(j) => j,
        };
        if mx < 40.0 + self.items[j].x {
            if !self.is_default(j) {
                self.reset(j)
            }
            return;
        }
        if self.on_reset(j, mx) {
            if !self.is_default(j) {
                self.close_drop(now);
                self.reset(j);
                self.items[j].t_click = now;
                sounds.push(("!click-short-confirm", 1.0))
            }
            return;
        }
        // an add-on row's settings button (greyed out: does nothing, and doesn't toggle the add-on either)
        if self.on_gear(j, mx) {
            if let Some(Some(sub)) = self.items[j].gear {
                sounds.push(("!click-short-confirm", 1.0));
                self.open_view(sub, now)
            }
            return;
        }
        match &self.items[j].kind {
            Kind::Check { key, def } => {
                let (k, v) = (*key, !self.cfg.bool(key, *def));
                self.cfg.set(k, if v { "1".into() } else { "0".into() });
                self.items[j].t_click = now;
                sounds.push((if v { "!check-on" } else { "!check-off" }, 1.0));
            }
            // the header toggles the list
            Kind::Drop { .. } if self.drop.is_some_and(|(d, _)| d == j) => self.close_drop(now),
            Kind::Drop { opts, .. } if !opts.is_empty() => {
                self.close_drop(now);
                self.drop = Some((j, now));
                self.drop_close = None;
                sounds.push(("select-expand", 1.0))
            }
            Kind::Button { .. } => {
                self.items[j].t_click = now;
                self.clicked = self.items[j].terms.first().cloned();
                sounds.push(("!click-short-confirm", 1.0));
                if self.clicked.as_deref() == Some("general_login") {
                    self.perform_login()
                }
                // "Create an account" for an account being added: on the server typed so far
                else if self.adding
                    && self.clicked == Some(self.l("Options_CreateAnAccount").to_lowercase())
                    && !self.use_typed_server()
                {
                    self.clicked = None
                }
            }
            Kind::Field { which } => {
                let w = *which;
                self.focus_field(Some(w), now, sounds)
            }
            Kind::Link => self.clicked = Some("options_loggedin".into()),
            Kind::Spinner { .. } => self.clicked = Some("options_logout".into()),
            // The next set
            Kind::SkinPreview => {
                self.preview.set = (self.preview.set + 1) % PREVIEW_SETS.len();
                self.preview.show(now)
            }
            _ => {}
        }
    }

    fn close_drop(&mut self, now: f64) {
        if let Some((d, t)) = self.drop.take() {
            self.drop_close = Some((d, now, now - t))
        }
        self.drop_hov = None;
    }

    fn slider_at(&mut self, j: usize, mx: f32, h: f32) -> Option<f64> {
        let (bx, bw) = self.bar_geom(j, h);
        let Kind::Slider { min, max, .. } = self.items[j].kind else {
            return None;
        };
        Some(min + ((mx - bx) / bw).clamp(0.0, 1.0) as f64 * (max - min))
    }

    /// Clamp, round int settings; `sliderbar` at 1 + 0.2·fraction when dragging / stepping;
    /// live sliders store at once, the others on `commit` (mouse up / arrow keys)
    fn set_slider(
        &mut self,
        j: usize,
        v: f64,
        commit: bool,
        sound: bool,
        sounds: &mut Vec<(&'static str, f32)>,
    ) {
        let Kind::Slider {
            key,
            min,
            max,
            int,
            live,
            ..
        } = &self.items[j].kind
        else {
            return;
        };
        let (key, min, max, int, live) = (*key, *min, *max, *int, *live);
        let v = if int {
            v.round()
        } else {
            (v * 100.0).round() / 100.0
        }
        .clamp(min, max);
        let old = self.value(j);
        if v != old {
            if sound {
                sounds.push(("sliderbar", 1.0 + ((v - min) / (max - min)) as f32 * 0.2))
            }
            self.items[j].nub = (((old - min) / (max - min)) as f32, self.last_t);
        }
        if live || commit {
            self.cfg.set(
                key,
                if int {
                    (v as i64).to_string()
                } else {
                    v.to_string()
                },
            );
            self.items[j].pending = None
        } else {
            self.items[j].pending = Some(v)
        }
    }

    fn bar_at(&self, now: f64) -> [f32; 2] {
        let e = out_back((now - self.bar.2) / 140.0) as f32;
        [0, 1].map(|k| self.bar.0[k] + (self.bar.1[k] - self.bar.0[k]) * e)
    }

    fn sections(&self) -> Vec<usize> {
        (0..self.items.len())
            .filter(|&j| matches!(self.items[j].kind, Kind::Section { .. }))
            .collect()
    }

    /// Advance to `now` (ms). Returns sounds (name, pitch) and whether the panel took the input.
    pub fn update(
        &mut self,
        now: f64,
        i: &In,
        (sw, sh): (usize, usize),
    ) -> (Vec<(&'static str, f32)>, bool) {
        self.poll_language();
        if let Some(v) = self.account_pick.take() {
            self.pick_account(&v, now)
        }
        let dt = (now - self.last_t).clamp(0.0, 100.0) as f32;
        self.last_t = now;
        let fr = dt / (1000.0 / 60.0);
        let mut sounds = vec![];
        let h = sh as f32;
        let r = h / 480.0;
        self.view_x = sw as f32 / r / 2.0 - 40.0 - COL / 2.0;
        // open / close slide: w → 275, alpha → 1, at 0.1 per 60 Hz frame
        let (tw, ta) = if self.open {
            (COL + 1.0, 1.0)
        } else {
            (0.0, 0.0)
        };
        // (NXUI: its own timed curve; the screen behind turns with it)
        if crate::extras::nxui::on() {
            self.nxui_open_step(now, tw, ta)
        } else if fr < 4.0 && (self.w > 0.0 || self.w != tw) {
            let rate = 0.1;
            self.w -= (self.w - tw) * rate * fr;
            self.a -= (self.a - ta) * rate * fr;
            if self.w < 1.0 {
                (self.w, self.a) = (0.0, 0.0)
            }
        }
        let press = i.left && !self.prev_left;
        let release = !i.left && self.prev_left;
        // the back button is above the panel: it takes hover and clicks first
        // (NXUI: no back button)
        let (back_hov, back_click) = if self.open && !crate::extras::nxui::on() {
            let mut bs = vec![];
            let hc = self.back.update(
                now,
                (i.mouse.0 / r, i.mouse.1 / r),
                press,
                self.beat,
                &mut bs,
            );
            sounds.extend(bs.into_iter().map(|n| (n, 1.0)));
            hc
        } else {
            (false, false)
        };
        // (over the overlay it closes the overlay)
        if back_click {
            if self.view.is_some() {
                self.close_view(now)
            } else {
                self.set_open(false, now)
            }
            return (sounds, true);
        }
        let press = press && !back_hov;
        self.prev_left = i.left;
        if !self.open && self.w == 0.0 {
            return (sounds, false);
        }
        let typing = i
            .edits
            .iter()
            .any(|e| !e.text.is_empty() || e.key == Key::Back);
        if i.mouse != self.prev_mouse {
            self.last_move = now
        }
        if i.mouse != self.prev_mouse || i.left || i.wheel != 0.0 || typing {
            self.last_input = now
        }
        self.prev_mouse = i.mouse;
        // closes after 30 s without input
        if self.open && now - self.last_input > 30000.0 {
            self.set_open(false, now)
        }
        if self.close_at.is_some_and(|t| now >= t) {
            self.close_at = None;
            self.set_open(false, now)
        }
        let (mx, my) = (i.mouse.0 / r, i.mouse.1 / r);
        // the overlay takes all of the input; a press outside its box (with no list open) closes it
        // (NXUI: nearly all of its background is there from the start of the slide)
        let inside = self.open
            && (mx
                < 40.0
                    + if crate::extras::nxui::on() {
                        COL
                    } else {
                        self.w
                    }
                || self.view.is_some());
        let (lo, hi) = self.pointer_area();
        let in_area = self.open && mx >= lo && mx < hi;
        if self.view.is_some() && press && !in_area && self.drop.is_none() {
            self.close_view(now);
            return (sounds, true);
        }
        // NXUI: the darkened screen right of the panel takes the mouse
        let nxui = crate::extras::nxui::on() && self.open;
        if self.nxui_click_outside(press, inside, now) {
            return (sounds, true);
        }
        // the Esc that closes the panel is still the panel's (else the menu behind sees it and exits)
        let was_open = self.open;
        // search box: typing goes there; Esc clears it first, then closes
        if self.open {
            if let Some(f) = self.focus {
                // a sign-in box has the typing; Enter signs in, Esc leaves the box. The password box can't be copied from.
                let edits: Vec<Edit> = i
                    .edits
                    .iter()
                    .filter(|e| {
                        f == 0 || !(e.ctrl && matches!(e.key, Key::C | Key::X | Key::Insert))
                    })
                    .cloned()
                    .collect();
                sounds.extend(
                    self.field_edit
                        .apply(&mut self.fields[f], &edits, true, 0)
                        .into_iter()
                        .map(|s| (s, 1.0)),
                );
                if edits.iter().any(|e| e.key == Key::Enter) {
                    if f < 2 || f == 4 {
                        self.perform_login()
                    } else {
                        self.focus_field(None, now, &mut sounds)
                    }
                }
                if i.escape {
                    self.focus_field(None, now, &mut sounds)
                }
            } else if self.view.is_some() {
                if i.escape {
                    self.close_view(now)
                }
            } else {
                // the search box is disabled in login-only mode
                if !self.login_only {
                    // stable's pSearchBox: 20 characters, the caret kept at the end
                    sounds.extend(
                        self.search_edit
                            .apply(&mut self.search, i.edits, false, 20)
                            .into_iter()
                            .map(|s| (s, 1.0)),
                    );
                }
                if i.escape {
                    if self.search.is_empty() {
                        self.set_open(false, now)
                    } else {
                        self.search.clear()
                    }
                }
            }
        }
        // stable re-checks the frame limiter warning every update and lays the panel out again when it changes
        let unlimited = self.cfg.str("FrameSync") == Some("Unlimited");
        if let Some(it) = self.items.iter_mut().find(|it| it.label == LIMITER_WARNING) {
            it.hidden = !unlimited
        }
        // the same for the windowed-latency warning (windowed, with a compositor: assumed), the compatibility warning (on GLES) and the
        // letterbox position sliders (letterboxing on)
        let fs = self.cfg.bool("Fullscreen", true);
        let lb = self.cfg.bool("Letterboxing", fs);
        let (windowed, compat) = (
            self.l("Options_FullscreenLatencyWarning"),
            self.l("Options_CompatibilityModeWarning"),
        );
        for it in &mut self.items {
            if it.label == windowed {
                it.hidden = fs
            } else if it.label == compat {
                it.hidden = !self.gles
            } else if matches!(
                it.kind,
                Kind::Slider {
                    key: "LetterboxPositionX" | "LetterboxPositionY",
                    ..
                }
            ) {
                it.hidden = !lb
            }
        }
        self.account_form();
        self.layout(h);
        // the Skin subsection is the item before the skin preview, Song Select's the one before the minimum stars; same target as a sidebar jump
        let at = |f: &dyn Fn(&Kind) -> bool| self.items.iter().position(|it| f(&it.kind));
        let to = self.jump.take().and_then(|j| match j {
            Jump::Skin => at(&|k| matches!(k, Kind::SkinPreview)).map(|k| k - 1),
            Jump::SongSelect => at(&|k| {
                matches!(
                    k,
                    Kind::Slider {
                        key: "DisplayStarsMinimum",
                        ..
                    }
                )
            })
            .map(|k| k - 1),
            Jump::Addons => at(&|k| {
                matches!(
                    k,
                    Kind::Section {
                        icon: extras::ADDONS_ICON
                    }
                )
            }),
        });
        if let Some(k) = to {
            if self.items[k].h < 0.0 {
                self.search.clear();
                self.layout(h)
            }
            self.scroll.go(
                (self.items[k].y - 70.0 - 48.0).clamp(0.0, self.scroll.max),
                -0.99,
            );
        }
        // sidebar width: 140 while hovered, after a 300 ms timer (which only runs once the mouse rested 200 ms); smoothed by 0.8^frames
        // (login-only: the hidden tabs take no hover, so the strip never expands)
        let target = if self.open && !self.login_only && mx < self.side {
            140.0
        } else {
            40.0
        };
        let mut goal = self.side;
        if self.side_t > 0.0 {
            if target != self.side && (target == 40.0 || now - self.last_move > 200.0) {
                self.side_t -= dt
            }
        } else {
            goal = target
        }
        if self.side != goal {
            self.side = (goal + (self.side - goal) * 0.8f32.powf(fr)).max(40.0)
        }
        // (NXUI: lands on its target once within the 1 unit where stable stops easing it (stable then holds it there for 300 ms
        // at a time and creeps on a frame per hold, so it rests a fraction off and the sidebar overlaps the column's background)
        if crate::extras::nxui::on() && (self.side - target).abs() < 1.0 {
            self.side = target
        }
        if (self.side - target).abs() < 1.0 {
            self.side_t = 300.0
        }
        // wheel: 100 per notch from where the scroll would come to rest; over the sidebar it's the sidebar's own scroll area's
        // (not while a press on something clickable is held, anywhere: stable's scroll areas ignore the wheel then)
        if in_area && i.wheel != 0.0 && !crate::click::held() {
            if self.scroll.vel * i.wheel > 0.0 {
                self.scroll.vel = 0.0
            }
            let to = self.scroll.target() - 100.0 * i.wheel;
            self.scroll.go(to, 0.0);
        }
        // slider press (runs before the scroll at Highest priority): sliding starts once the mouse is > 2.5 sideways
        // while still < 5 vertically from the press; 5 vertically first makes it a scroll for good (press y = −∞). Release: sliding, or still
        // within 5 vertically → set the value and commit.
        if let Some((d, p0, sliding)) = self.drag {
            let (dx, dy) = (mx - p0.0, my - p0.1);
            if !sliding && dy.abs() >= 5.0 {
                self.drag = None
            } else {
                let sliding = sliding || dx.abs() > 2.5;
                // (a drag-scroll already started stays frozen until the release, as stable's scroll area stays dragging)
                if sliding {
                    self.pressed = None;
                    if let Some(v) = self.slider_at(d, mx, h) {
                        self.set_slider(d, v, false, true, &mut sounds)
                    }
                }
                if release {
                    if let Some(v) = self.slider_at(d, mx, h) {
                        self.set_slider(d, v, true, false, &mut sounds)
                    }
                    self.drag = None;
                    self.pressed = None;
                } else {
                    self.drag = Some((d, p0, sliding))
                }
                if sliding {
                    return (sounds, true);
                }
            }
        }
        // drag-scroll: the content follows the mouse (overscroll at half strength); the velocity is a smoothed mouse speed, kept on release
        // (minus 0.95^ms beyond 66 ms of standing still), then the normal decay runs
        // (the panel has no scrollbar thumb)
        self.pan
            .update(&mut self.scroll, (mx, my), i.left, in_area, false, dt, 1.0);
        let panning = self.pan.dragging();
        if !panning {
            self.scroll.step(dt)
        }
        let sy = self.scroll.pos;
        // active section: the last one whose (y − 70) − H/4 is above the scroll position
        // (kept while the overlay is open: its scroll isn't the panel's)
        let mut act = None;
        for j in 0..self.items.len() {
            if self.view.is_some() {
                act = self.active;
                break;
            }
            if self.items[j].h < 0.0 {
                continue;
            }
            if self.items[j].y - 70.0 - 120.0 > sy {
                break;
            }
            if matches!(self.items[j].kind, Kind::Section { .. }) {
                act = Some(j)
            }
        }
        if act != self.active {
            for a in [self.active, act].into_iter().flatten() {
                self.active_t[a] = now
            }
            self.active = act
        }
        // sidebar buttons: click scrolls to the section (clears a search that hides it)
        if self.open && press && mx < self.side && !self.login_only && self.view.is_none() {
            let secs = self.sections();
            let (top, pitch) = side_rows(secs.len());
            if let Some(&s) = secs
                .iter()
                .enumerate()
                .find(|(k, _)| {
                    (top + *k as f32 * pitch..top + (*k + 1) as f32 * pitch).contains(&my)
                })
                .map(|(_, s)| s)
            {
                sounds.push(("select-expand", 1.0));
                crate::click::landed();
                if self.items[s].h < 0.0 {
                    self.search.clear();
                    self.layout(h)
                }
                // The section's top (y − 70) less H/10, clamped to the scroll range, decay −0.99
                let to = (self.items[s].y - 70.0 - 48.0).clamp(0.0, self.scroll.max);
                self.scroll.go(to, -0.99);
            }
            return (sounds, true);
        }
        // an open dropdown takes the next click: an option, or anywhere else to close it
        // hovering an option: (187,17,119) and "click-short"; picking one: "click-short-confirm"
        if let Some((d, _)) = self.drop {
            let k = self.drop_option_at(d, mx, my, now, h);
            let header = |o: &Self, k: usize| matches!(&o.items[d].kind, Kind::Drop { opts, .. } if opts[k].1 == DROP_HEADER);
            let hov = k.filter(|&k| !header(self, k));
            if hov != self.drop_hov {
                if hov.is_some() {
                    sounds.push(("click-short", 1.0))
                }
                self.drop_hov = hov
            }
            // a press off the list and off its header closes it and is consumed (Highest input priority); on an option or the header it waits
            // for the release like any other control (and may become a drag-scroll)
            if press {
                let (x0, y0, lw) = self.drop_geom(d, h);
                let on_header =
                    mx >= x0 && mx <= x0 + lw + 2.0 && my >= y0 - sy && my < y0 - sy + 15.0;
                match k {
                    Some(k) => {
                        self.pressed = Some((Press::Option(k), (mx, my)));
                        crate::click::landed()
                    }
                    None if on_header => {
                        self.pressed = Some((Press::Row(d), (mx, my)));
                        crate::click::landed()
                    }
                    None => {
                        self.close_drop(now);
                        return (sounds, true);
                    }
                }
            }
        }
        // release: the pressed control clicks if the mouse moved < 10 units since the press
        if release {
            if let Some((p, p0)) = self.pressed.take() {
                if (mx - p0.0).hypot(my - p0.1) < 10.0 {
                    self.click(p, p0, now, &mut sounds)
                }
            }
        }
        if panning {
            return (sounds, true);
        }
        // hover highlight: rows of non-header items from the sidebar edge; click on a row = click on its control
        let mut hov = None;
        if in_area {
            // the open list is on top: over one of its options the dropdown keeps the hover, not the row under it
            if let (Some((d, _)), Some(_)) = (self.drop, self.drop_hov) {
                hov = Some(d)
            } else if !back_hov {
                hov = (0..self.items.len()).find(|&j| {
                    let it = &self.items[j];
                    it.h >= 0.0
                        && (self.view.is_none() || self.in_view(j))
                        && !matches!(it.kind, Kind::Section { .. } | Kind::Sub)
                        && my >= it.y - sy - 5.0
                        && my < it.y - sy + it.h + 5.0
                })
            }
        }
        // a rebuilt list (sign-in) forgets its hovered row with the bar still lit: it fades out, or slides to the row now under the mouse
        if hov != self.hover || (hov.is_none() && self.bar_fade.1) {
            match hov {
                Some(j) => {
                    sounds.push(("click-short", 1.0));
                    let to = [self.items[j].y - 5.0, self.items[j].h + 10.0];
                    self.bar = (
                        if self.bar_fade.1 {
                            self.bar_at(now)
                        } else {
                            to
                        },
                        to,
                        now,
                    );
                    if !self.bar_fade.1 {
                        self.bar_fade = (now, true)
                    }
                }
                None => self.bar_fade = (now, false),
            }
            if let Some(o) = self.hover {
                self.items[o].t_hover = None
            }
            if let Some(j) = hov {
                if let Kind::Button { .. } = self.items[j].kind {
                    self.items[j].t_hover = Some(now);
                    sounds.push(("click-short", 1.0))
                }
            }
            self.hover = hov;
        }
        // a press anywhere on the column may become a drag-scroll
        if press {
            self.pan.arm((mx, my), in_area)
        }
        // a press anywhere but on a sign-in box takes the focus off it
        if press
            && self.focus.is_some()
            && !hov.is_some_and(|j| matches!(self.items[j].kind, Kind::Field { .. }))
        {
            self.focus_field(None, now, &mut sounds)
        }
        // a press on a row: the control acts on release (`click`); a slider bar also arms its slide
        if let (Some(j), true, None) = (hov.filter(|&j| !self.items[j].off), press, self.pressed) {
            self.pressed = Some((Press::Row(j), (mx, my)));
            crate::click::landed();
            if let Kind::Slider { .. } = self.items[j].kind {
                let (bx, bw) = self.bar_geom(j, h);
                if mx >= 40.0 + self.items[j].x && mx >= bx && mx <= bx + bw {
                    self.drag = Some((j, (mx, my), false))
                }
            }
        }
        // arrow keys step the hovered slider (1 for int settings, else 0.01)
        if let Some(j) = self.hover.filter(|&j| !self.items[j].off) {
            if let Kind::Slider { int, .. } = self.items[j].kind {
                let d =
                    (i.right_key as i32 - i.left_key as i32) as f64 * if int { 1.0 } else { 0.01 };
                if d != 0.0 {
                    let v = self.value(j) + d;
                    self.set_slider(j, v, true, true, &mut sounds)
                }
            }
        }
        (
            sounds,
            inside || back_hov || nxui || (was_open && (i.escape || typing)),
        )
    }

    /// text sprite with its top at `y` and `ax` (0 left, 0.5 centre, 1 right) of its width at `x` (virtual units)
    fn put(
        &self,
        cv: &mut Canvas,
        img: Arc<Image>,
        x: f32,
        y: f32,
        ax: f32,
        col: [u8; 3],
        alpha: f32,
        r: f32,
    ) {
        self.put_rot(cv, img, x, y, ax, col, alpha, r, 0.0)
    }

    /// `put` (left-anchored) cut to its top `max_h` virtual units: stable draws a bounded pText into a texture of the bounds' height, so
    /// the lines a long text wraps to below that are cut off (a dropdown's skin name shows its first line only).
    #[allow(clippy::too_many_arguments)]
    fn put_cut(
        &self,
        cv: &mut Canvas,
        img: Arc<Image>,
        x: f32,
        y: f32,
        max_h: f32,
        col: [u8; 3],
        alpha: f32,
        r: f32,
    ) {
        if alpha <= 0.0 {
            return;
        }
        let (iw, ih) = (img.w as f32, img.h as f32);
        let h = ih.min((max_h * r).round()).max(0.0);
        if h <= 0.0 {
            return;
        }
        let (px, py) = ((x * r).round(), (y * r).round());
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: px + iw / 2.0,
            cy: py + h / 2.0,
            w: iw,
            h,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, h / ih],
            tint: col.map(|c| c as f32 / 255.0),
            alpha,
            additive: false,
        });
    }

    /// `put`, rotated by `ang` (rad, clockwise) about the anchor point on the top edge
    #[allow(clippy::too_many_arguments)]
    fn put_rot(
        &self,
        cv: &mut Canvas,
        img: Arc<Image>,
        x: f32,
        y: f32,
        ax: f32,
        col: [u8; 3],
        alpha: f32,
        r: f32,
        ang: f32,
    ) {
        if alpha <= 0.0 {
            return;
        }
        let (iw, ih) = (img.w as f32, img.h as f32);
        let (px, py) = ((x * r - iw * ax).round() + iw * ax, (y * r).round());
        // centre = pivot + R(ang) · (centre − pivot)
        let (dx, dy) = (iw * (0.5 - ax), ih / 2.0);
        let (sn, cs) = ang.sin_cos();
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: px + dx * cs - dy * sn,
            cy: py + dx * sn + dy * cs,
            w: iw,
            h: ih,
            ang,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: col.map(|c| c as f32 / 255.0),
            alpha,
            additive: false,
        });
    }

    /// textured sprite centred at (x, y) virtual, `scale` × its 0.625-per-texel size; `w` overrides the width (virtual)
    #[allow(clippy::too_many_arguments)]
    fn tex(
        cv: &mut Canvas,
        sp: &Sp,
        x: f32,
        y: f32,
        scale: f32,
        w: Option<f32>,
        col: [u8; 3],
        alpha: f32,
        r: f32,
    ) {
        if alpha <= 0.0 {
            return;
        }
        let k = 0.625 * scale / sp.scale as f32;
        let (tw, th) = (w.unwrap_or(sp.img.w as f32 * k), sp.img.h as f32 * k);
        cv.cmds.push(Cmd::Sprite {
            img: sp.img.clone(),
            cx: x * r,
            cy: y * r,
            w: tw * r,
            h: th * r,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: col.map(|c| c as f32 / 255.0),
            alpha,
            additive: false,
        });
    }

    fn rect(cv: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, col: [u8; 3], alpha: f32, r: f32) {
        // `Cmd::Tris` colours are 0..255
        if alpha > 0.0 {
            cv.rect(
                x0 * r,
                y0 * r,
                x1 * r,
                y1 * r,
                col.map(f32::from),
                alpha,
                false,
            )
        }
    }

    fn draw_item(&mut self, cv: &mut Canvas, j: usize, now: f64, sy: f32, a: f32, h: f32) {
        let from = cv.cmds.len();
        self.draw_item_parts(cv, j, now, sy, a, h);
        // greyed out: stable's Color.Gray on every sprite of the control
        if self.items[j].off {
            const GREY: f32 = 128.0 / 255.0;
            for c in &mut cv.cmds[from..] {
                match c {
                    Cmd::Sprite { tint, .. } => *tint = tint.map(|v| v * GREY),
                    Cmd::Tris { rgb, .. } => *rgb = rgb.map(|v| v * GREY),
                    _ => {}
                }
            }
        }
    }

    fn draw_item_parts(&mut self, cv: &mut Canvas, j: usize, now: f64, sy: f32, a: f32, h: f32) {
        let r = h / 480.0;
        let (x, y, ih) = (
            40.0 + self.items[j].x,
            self.items[j].y - sy,
            self.items[j].h,
        );
        if y > 480.0 || y + ih + 10.0 < 0.0 {
            return;
        }
        let label = self.items[j].label.clone();
        // reset strip: 6×1 gradient (255,186,0) alpha 255→5 stretched to 12 × (h+10) at (−5, −5), additive
        if !self.is_default(j) {
            let alphas = [255u8, 160, 120, 80, 40, 5];
            let img = Arc::new(Image {
                w: 6,
                h: 1,
                rgba: alphas.iter().flat_map(|&al| [255, 186, 0, al]).collect(),
            });
            cv.cmds.push(Cmd::Sprite {
                img,
                cx: (x - 5.0 + 6.0) * r,
                cy: (y - 5.0 + (ih + 10.0) / 2.0) * r,
                w: 12.0 * r,
                h: (ih + 10.0) * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: a,
                additive: true,
            });
        }
        self.nxui_reset_button(cv, j, now, (x, y, ih), a, h);
        match &self.items[j].kind {
            Kind::Section { .. } => {
                // uppercase 24 pt, right-aligned 10 from the column's right edge; blue α0.4, the active one α1 and lightened (100 ms)
                let on = self.active == Some(j);
                let t = ((now - self.active_t[j]) / 100.0).clamp(0.0, 1.0) as f32;
                let k = if on {
                    t
                } else {
                    1.0 - t * (self.active_t[j] > f64::MIN) as i32 as f32
                };
                let lit = lighten(BLUE, 0.4);
                let col = [0, 1, 2]
                    .map(|c| (BLUE[c] as f32 + (lit[c] as f32 - BLUE[c] as f32) * k) as u8);
                if let Some(img) = self.text(Face::Light, &label.to_uppercase(), 24.0, h, None) {
                    self.put(
                        cv,
                        img,
                        40.0 + self.w - 10.0,
                        y,
                        1.0,
                        col,
                        (0.4 + 0.6 * k) * a,
                        r,
                    )
                }
            }
            Kind::Sub => {
                // uppercase (from `Tree::sub`; an appended server domain keeps its case) 12 pt bold at +10; a 2 px white α40 line at +5 down the group
                if let Some(img) = self.text(Face::Bold, &label, 12.0, h, None) {
                    self.put(cv, img, x + 10.0, y, 0.0, WHITE, a, r)
                }
                let mut len = ih + 5.0;
                for c in 0..self.items.len() {
                    if self.items[c].parent == Some(j) && self.items[c].h >= 0.0 {
                        len += self.items[c].h + 10.0
                    }
                }
                Self::rect(cv, x + 5.0, y, x + 7.0, y + len, WHITE, 40.0 / 255.0 * a, r);
            }
            Kind::Check { key, def } => {
                let on = self.cfg.bool(key, *def);
                // circle-full / circle-empty, pink, 0.8; toggling pops from ×1.2 (on) / ×0.8 (off) over 350 ms (ease out)
                let e = ease_out(((now - self.items[j].t_click) / 350.0) as f32);
                let pop = if self.items[j].t_click == f64::MIN {
                    1.0
                } else if on {
                    1.2 - 0.2 * e
                } else {
                    0.8 + 0.2 * e
                };
                if let Some(t) = &self.tex {
                    Self::tex(
                        cv,
                        if on { &t.full } else { &t.empty },
                        x + 8.0,
                        y + ih / 2.0,
                        0.8 * pop,
                        None,
                        PINK,
                        a,
                        r,
                    )
                }
                let wrap = self.check_wrap(j);
                if let Some(img) = self.text(Face::Light, &label, 12.0, h, Some(wrap)) {
                    let ty = y + ih / 2.0 - img.h as f32 / r / 2.0;
                    let sw = self.draw_star(cv, j, x + 16.0, ty, a, r, h);
                    self.put(cv, img, x + 16.0 + sw, ty, 0.0, WHITE, a, r)
                }
                // an add-on row's settings button: lit while hovered, greyed out when the add-on has nothing to set
                if let Some(g) = self.items[j].gear {
                    let lit = self.hover == Some(j) && self.on_gear(j, self.prev_mouse.0 / r);
                    let (col, ga) = match g {
                        None => ([128; 3], 0.4),
                        Some(_) if lit => (WHITE, 1.0),
                        Some(_) => ([190; 3], 1.0),
                    };
                    if let Some(img) = self.text(Face::Awesome, "\u{f013}", 14.0, h, None) {
                        let (iw, gh) = (img.w as f32 / r, img.h as f32 / r);
                        self.put(
                            cv,
                            img,
                            x + ELEM - GEAR_W / 2.0 - iw / 2.0,
                            y + ih / 2.0 - gh / 2.0,
                            0.0,
                            col,
                            ga * a,
                            r,
                        )
                    }
                }
            }
            Kind::Slider { min, max, .. } => {
                let (min, max) = (*min, *max);
                let sw = self.draw_star(cv, j, x, y, a, r, h);
                if let Some(img) = self.text(Face::Light, &label, 12.0, h, None) {
                    self.put(cv, img, x + sw, y, 0.0, WHITE, a, r)
                }
                let (bx, bw) = self.bar_geom(j, h);
                let frac = ((self.value(j) - min) / (max - min)) as f32;
                // the nub moves over 100 ms (ease out)
                let (from, t0) = self.items[j].nub;
                let f = if from.is_nan() {
                    frac
                } else {
                    from + (frac - from) * ease_out(((now - t0) / 100.0) as f32)
                };
                let cy = y + ih / 2.0;
                let nx = bx + bw * f;
                let nw = self.tex.as_ref().map_or(10.0, |t| {
                    t.empty.img.w as f32 * 0.625 / t.empty.scale as f32
                });
                Self::rect(cv, bx, cy, (nx - nw / 2.0).max(bx), cy + 0.94, PINK, a, r);
                Self::rect(
                    cv,
                    (nx + nw / 2.0).min(bx + bw),
                    cy,
                    bx + bw,
                    cy + 0.94,
                    PINK,
                    0.5 * a,
                    r,
                );
                if let Some(t) = &self.tex {
                    Self::tex(cv, &t.empty, nx, cy, 1.0, None, PINK, a, r)
                }
            }
            Kind::Drop { key, def, opts, .. } => {
                let v = if key.is_empty() || *key == ACCOUNT {
                    def.clone()
                } else {
                    self.cfg.str(key).unwrap_or(def).to_string()
                };
                let cur = opts.iter().find(|o| o.1 == v).map_or(v, |o| o.0.clone());
                let sw = self.draw_star(cv, j, x, y, a, r, h);
                if let Some(img) = self.text(Face::Light, &label, 12.0, h, None) {
                    self.put(cv, img, x + sw, y, 0.0, WHITE, a, r)
                }
                let (x0, _, lw) = self.drop_geom(j, h);
                // header: (0,0,0,128) box 15 high, corners rounded 5 (× H/768 px), (187,17,119) while hovered; 13 pt text; chevron at the right
                let hovered = self.hover == Some(j);
                let (bg, ba) = if hovered {
                    ([187, 17, 119], 1.0)
                } else {
                    ([0, 0, 0], 128.0 / 255.0)
                };
                rrect(cv, x0, y, x0 + lw + 2.0, y + 15.0, [RAD; 4], bg, ba * a, r);
                // (a name wrapping to more lines shows its first: cut to the 15-unit box, as stable's bounded header text)
                if let Some(img) = self.text(Face::Light, &cur, 13.0, h, Some(lw)) {
                    self.put_cut(cv, img, x0 + 2.0, y, 15.0, WHITE, a, r)
                }
                if let Some(img) = self.text(Face::Awesome, "\u{f078}", 14.0, h, None) {
                    let (iw, ih2) = (img.w as f32 / r, img.h as f32 / r);
                    self.put(
                        cv,
                        img,
                        x0 + lw - 8.0 - iw / 2.0,
                        y + 8.0 - ih2 / 2.0,
                        0.0,
                        WHITE,
                        a,
                        r,
                    )
                }
            }
            Kind::Button { colour } => {
                // button-left / -middle / -right at 20 high; colour − 20 (hover: the colour, 50 ms); click flashes white over 400 ms
                let base = colour.map(|c| c.saturating_sub(20));
                let hk = self.items[j]
                    .t_hover
                    .map_or(0.0, |t| ((now - t) / 50.0).clamp(0.0, 1.0) as f32);
                let mut col = [0, 1, 2]
                    .map(|c| (base[c] as f32 + (colour[c] as f32 - base[c] as f32) * hk) as u8);
                let fl = ((now - self.items[j].t_click) / 400.0).clamp(0.0, 1.0) as f32;
                if fl < 1.0 {
                    col = [0, 1, 2].map(|c| (255.0 + (col[c] as f32 - 255.0) * fl) as u8)
                }
                if let Some(t) = &self.tex {
                    let s = |sp: &Sp| 20.0 / (sp.img.h as f32 * 0.625 / sp.scale as f32);
                    let (sl, sr) = (s(&t.b_left), s(&t.b_right));
                    let lw = t.b_left.img.w as f32 * 0.625 / t.b_left.scale as f32 * sl;
                    let rw = t.b_right.img.w as f32 * 0.625 / t.b_right.scale as f32 * sr;
                    Self::tex(cv, &t.b_left, x + lw / 2.0, y + 10.0, sl, None, col, a, r);
                    Self::tex(
                        cv,
                        &t.b_mid,
                        x + ELEM / 2.0,
                        y + 10.0,
                        s(&t.b_mid),
                        Some(ELEM - lw - rw),
                        col,
                        a,
                        r,
                    );
                    Self::tex(
                        cv,
                        &t.b_right,
                        x + ELEM - rw / 2.0,
                        y + 10.0,
                        sr,
                        None,
                        col,
                        a,
                        r,
                    );
                }
                if let Some(img) = self.text(Face::Regular, &label, 12.0, h, None) {
                    let (tw, th) = (img.w as f32 / r, img.h as f32 / r);
                    // the star and the text centred together
                    let sw = self.draw_star(
                        cv,
                        j,
                        x + ELEM / 2.0 - (tw + self.star_w(j)) / 2.0,
                        y + 10.0 - th / 2.0,
                        a,
                        r,
                        h,
                    );
                    self.put(
                        cv,
                        img,
                        x + ELEM / 2.0 + sw / 2.0,
                        y + 10.0 - th / 2.0,
                        0.5,
                        WHITE,
                        a,
                        r,
                    )
                }
            }
            Kind::Label { colour } => {
                let c = *colour;
                if let Some(img) = self.text(Face::Light, &label, 12.0, h, Some(ELEM)) {
                    self.put(cv, img, x, y, 0.0, c, a, r)
                }
            }
            Kind::Field { which } => {
                // label, then a 239-wide pTextBox 5 below it: (50,50,50) α80 with a 2 px (180,180,180) border, focused α200 with a white
                // one; bold 12 pt text (the password as '*'), the caret after the text before it
                let which = *which;
                let lh = ih / 2.0 - 2.5;
                let sw = self.draw_star(cv, j, x, y, a, r, h);
                if let Some(img) = self.text(Face::Light, &label, 12.0, h, None) {
                    self.put(cv, img, x + sw, y, 0.0, WHITE, a, r)
                }
                let focused = self.focus == Some(which);
                let (bg_a, border) = if focused {
                    (200.0, [255; 3])
                } else {
                    (80.0, [180; 3])
                };
                crate::collections::boxed(
                    cv,
                    [x, y + lh + 5.0, 239.0, lh],
                    [50; 3],
                    bg_a / 255.0,
                    border,
                    2.0,
                    a,
                    r,
                );
                crate::text_edit::text_box(
                    [x, y + lh + 5.0, x + 239.0, y + ih],
                    r,
                    &self.fields[which],
                    which == 1,
                );
                let shown = if which == 1 {
                    "*".repeat(self.fields[1].chars().count())
                } else {
                    self.fields[which].clone()
                };
                if let Some(img) = self.text(Face::Bold, &shown, 12.0, h, None) {
                    self.put(cv, img, x, y + lh + 5.0, 0.0, WHITE, a, r)
                }
                if focused && !shown.is_empty() {
                    let before = self
                        .field_edit
                        .before_caret(&self.fields[which])
                        .chars()
                        .count();
                    let pre: String = shown.chars().take(before).collect();
                    let tw = if pre.is_empty() {
                        0.0
                    } else {
                        self.tsize(Face::Bold, &pre, 12.0, h, None).0
                    };
                    let cx = x + (tw - 3.0).max(0.0);
                    let blink =
                        1.0 - 0.6 * ease_out((((now - self.focus_at) % 1000.0) / 1000.0) as f32);
                    Self::rect(
                        cv,
                        cx,
                        y + lh + 7.0,
                        cx + 1.25,
                        y + lh + 7.0 + 12.0 * 0.9375,
                        WHITE,
                        blink * a,
                        r,
                    );
                }
            }
            Kind::Link => {
                if let Some(img) = self.text(Face::Light, &label, 12.0, h, Some(ELEM)) {
                    self.put(cv, img, x, y, 0.0, WHITE, a, r)
                }
            }
            Kind::Spinner { colour } => {
                if let Some(sp) = self.tex.as_ref().and_then(|t| t.spinner.clone()) {
                    // pStatusDialog's spinner at half size: one turn per 1500 ms, popping 0.5 → 1.3 → 0.9 → 1 over its first 500 ms
                    let t = (now - self.items[j].t_click) as f32;
                    let lerp = |a: f32, b: f32, k: f32| a + (b - a) * k;
                    let pop = if t < 200.0 {
                        lerp(0.5, 1.3, ease_out(t / 200.0))
                    } else if t < 400.0 {
                        lerp(1.3, 0.9, ((t - 200.0) / 200.0).powi(2))
                    } else {
                        lerp(0.9, 1.0, ease_out(((t - 400.0) / 100.0).min(1.0)))
                    };
                    let k = 0.625 * 0.5 * pop / sp.scale as f32;
                    let ang = (t.max(0.0) % 1500.0) / 1500.0 * std::f32::consts::TAU;
                    cv.cmds.push(Cmd::Sprite {
                        img: sp.img.clone(),
                        cx: (x + 122.0) * r,
                        cy: (y + 15.0) * r,
                        w: sp.img.w as f32 * k * r,
                        h: sp.img.h as f32 * k * r,
                        ang,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: colour.map(|c| c as f32 / 255.0),
                        alpha: a,
                        additive: false,
                    });
                }
            }
            Kind::SkinPreview => {
                for (sprites, born, dying) in &self.preview.shown {
                    // new sprites fade in over 50 ms; replaced ones fade out over 100 ms from where they were
                    let fin = |t: f64| ((t - born) / 50.0).clamp(0.0, 1.0) as f32;
                    let fa = dying.map_or(fin(now), |d| {
                        fin(d) * (1.0 - ((now - d) / 100.0).clamp(0.0, 1.0) as f32)
                    });
                    for p in sprites {
                        Self::tex(
                            cv,
                            &p.sp,
                            x + p.x,
                            y + PREVIEW_H / 2.0,
                            p.scale,
                            None,
                            p.col,
                            fa * a,
                            r,
                        )
                    }
                }
            }
            Kind::Version => {
                // each line centred on its own; a blank line (the label's height) between the game build and the build info
                let hh = |t: &Option<Arc<Image>>| t.as_ref().map_or(0.0, |i| i.h as f32 / r);
                let mut lines = vec![];
                if crate::extras::enabled() {
                    let (name, game) = (
                        self.text(Face::Light, "osmium!", 12.0, h, None),
                        self.text(Face::Light, &label, 9.0, h, None),
                    );
                    lines.extend([
                        (hh(&name), name),
                        (hh(&game), game.clone()),
                        (hh(&game), None),
                    ]);
                    for l in BUILD.split('|') {
                        let t = self.text(Face::Light, l, 9.0, h, None);
                        lines.push((hh(&t), t))
                    }
                } else {
                    let t = self.text(Face::Light, &label, 12.0, h, None);
                    lines.push((hh(&t), t))
                }
                let mut top = y + (ih - lines.iter().map(|l| l.0).sum::<f32>()) / 2.0;
                for (th, t) in lines {
                    if let Some(img) = t {
                        self.put(cv, img, x + 122.0, top, 0.5, WHITE, a, r)
                    }
                    top += th;
                }
            }
        }
    }

    /// Option list: rows `lw + 2` × 17, bg (0,0,0,240), (187,17,119) while hovered; 12 pt text (header − 1), white,
    /// **bold** for the current value, padded (12, 3) × H/768 px; the first row has its top corners rounded, the last its bottom ones.
    /// Each row carries a FontAwesome chevron_right (10 pt at (6, 9)) coloured TransparentBlack: alpha byte 0 is ignored, so it is black,
    /// only visible on the hover colour. Positions/alpha: `drop_row`.
    /// The add-on settings overlay (osmium's own): the screen dimmed by black α0.5 and a column-wide box in the middle, both fading in
    /// over 200 ms; the add-on's name (20 pt) and "Settings" (14 pt, pink) on top as the panel's title, its controls under them as the
    /// panel draws its own (hover bar, open list, scrollbar), clipped to the box.
    fn draw_view(&mut self, cv: &mut Canvas, now: f64, a: f32) {
        let Some(v) = &self.view else { return };
        let (sub, k) = (v.sub, a * ((now - v.at) / 200.0).clamp(0.0, 1.0) as f32);
        let h = cv.h as f32;
        let r = h / 480.0;
        let (x0, x1) = (40.0 + self.view_x, 40.0 + self.view_x + COL);
        let sy = self.scroll.pos;
        cv.rect(0.0, 0.0, cv.w as f32, h, [0.0; 3], 0.5 * k, false);
        let from = cv.cmds.len();
        cv.rect(x0 * r, 0.0, x1 * r, h, DARK, 0.9 * k, false);
        let bar = self.bar_at(now);
        let fade = ((now - self.bar_fade.0) / if self.bar_fade.1 { 100.0 } else { 500.0 })
            .clamp(0.0, 1.0) as f32;
        let ba = if self.bar_fade.1 { fade } else { 1.0 - fade };
        if self.bar_fade.0 > f64::MIN {
            cv.rect(
                x0 * r,
                (bar[0] - sy) * r,
                x1 * r,
                (bar[0] + bar[1] - sy) * r,
                DARK,
                0.7 * ba * k,
                false,
            )
        }
        for j in 0..self.items.len() {
            if self.items[j].h >= 0.0 && self.in_view(j) {
                self.draw_item(cv, j, now, sy, k, h)
            }
        }
        // the title stays on top: the controls scroll under it
        cv.rect(x0 * r, 0.0, x1 * r, 90.0 * r, DARK, 0.9 * k, false);
        let cx = (x0 + x1) / 2.0;
        let name = self.items[sub].label.clone();
        if let Some(t) = self.text(Face::Light, &name, 20.0, h, Some(COL - 20.0)) {
            let tw = t.w as f32 / r;
            self.put_cut(cv, t, cx - tw / 2.0, 40.0, 25.0, WHITE, k, r)
        }
        if let Some(t) = self.text(Face::Light, "Settings", 14.0, h, None) {
            self.put(cv, t, cx, 65.0, 0.5, PINK, k, r)
        }
        let list = self.drop.map(|o| o.0).or(self.drop_close.map(|c| c.0));
        if let Some(d) = list.filter(|&d| self.in_view(d)) {
            self.draw_drop_list(cv, d, now, sy, k, h)
        }
        scrollbar(cv, x1, sy, self.scroll.max, k, r);
        clip(&mut cv.cmds[from..], x0 * r, x1 * r);
    }

    fn draw_drop_list(&mut self, cv: &mut Canvas, d: usize, now: f64, sy: f32, a: f32, h: f32) {
        let r = h / 480.0;
        let (x0, y0, lw) = self.drop_geom(d, h);
        let Kind::Drop { key, def, opts, .. } = &self.items[d].kind else {
            return;
        };
        let (opts, cur) = (
            opts.clone(),
            if key.is_empty() || *key == ACCOUNT {
                def.clone()
            } else {
                self.cfg.str(key).unwrap_or(def).to_string()
            },
        );
        let n = opts.len();
        let hov = if self.drop.is_some_and(|(o, _)| o == d) {
            self.drop_hov
        } else {
            None
        };
        let pad = (12.0 * 480.0 / 768.0, 3.0 * 480.0 / 768.0);
        for (k, (text, val)) in opts.iter().enumerate() {
            let Some((oy, fa)) = self.drop_row(d, k, n, now) else {
                continue;
            };
            let ry = y0 - sy + oy;
            let (bg, ba) = if hov == Some(k) {
                ([187, 17, 119], 1.0)
            } else if *val == DROP_HEADER {
                (BLUE, 1.0)
            } else {
                ([0, 0, 0], 240.0 / 255.0)
            };
            let rad = [
                if k == 0 { RAD } else { 0.0 },
                if k == 0 { RAD } else { 0.0 },
                if k + 1 == n { RAD } else { 0.0 },
                if k + 1 == n { RAD } else { 0.0 },
            ];
            rrect(
                cv,
                x0,
                ry,
                x0 + lw + 2.0,
                ry + 17.0,
                rad,
                bg,
                ba * fa * a,
                r,
            );
            let face = if *val == cur { Face::Bold } else { Face::Light };
            // (cut to the row's text rectangle: the 17-unit box less the padding above and below, as stable's padded bounded text)
            if let Some(img) = self.text(face, text, 12.0, h, Some(lw - pad.0)) {
                self.put_cut(
                    cv,
                    img,
                    x0 + pad.0,
                    ry + pad.1,
                    17.0 - 2.0 * pad.1,
                    WHITE,
                    fa * a,
                    r,
                )
            }
            if let Some(img) = self.text(Face::Awesome, "\u{f054}", 10.0, h, None) {
                let (iw, ih) = (img.w as f32 / r, img.h as f32 / r);
                self.put(
                    cv,
                    img,
                    x0 + 6.0 - iw / 2.0,
                    ry + 9.0 - ih / 2.0,
                    0.0,
                    [0; 3],
                    fa * a,
                    r,
                )
            }
        }
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        if self.w <= 0.0 {
            return;
        }
        let h = cv.h as f32;
        let r = h / 480.0;
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        // NXUI: the panel slides in (instead of being revealed), its background with the sidebar, over the screen pushed aside, as lazer's
        let slide = crate::extras::nxui::on().then(|| self.w / (COL + 1.0));
        let real_w = self.w;
        if slide.is_some() {
            self.nxui_behind(cv, r, now);
            self.w = COL + 1.0
        }
        let slide_from = cv.cmds.len();
        let (w, a) = (self.w, self.a);
        // under the overlay the panel stays where it was scrolled
        let (sy, smax) = self
            .view
            .as_ref()
            .map_or((self.scroll.pos, self.scroll.max), |v| {
                (v.main_scroll.pos, v.main_scroll.max)
            });
        let bg_a = (a * 4.0).min(1.0);
        // background: (8,8,8) α0.7, 314 wide, clipped to 40 + w
        // (NXUI: what's behind it blurred too, under a 0.75 -> 0 gradient right of the sidebar (cut off where the sidebar is, so the
        // two never overlap), and a soft shadow off its right edge)
        if slide.is_some() {
            crate::extras::nxui::blur_behind(cv, [0.0, 0.0, 314.0 * r, h], bg_a);
            let left = self.side * r;
            cv.cmds.push(Cmd::Clip(Some([left, 0.0, 314.0 * r, h])));
            nxui_ramp2(cv, [40.0 * r, 0.0, 314.0 * r, h], 0.75, 0.0, bg_a);
            cv.cmds.push(Cmd::Clip(None));
            nxui_ramp2(cv, [314.0 * r, 0.0, 334.0 * r, h], 0.4, 0.0, bg_a);
        } else {
            cv.rect(
                0.0,
                0.0,
                (40.0 + w).min(314.0) * r,
                h,
                DARK,
                0.7 * bg_a,
                false,
            )
        }
        let clip_from = cv.cmds.len();
        // hover highlight bar: (8,8,8) α0.7, 274 × (h + 10), OutBack 140 ms to the row; fades in 100 / out 500
        let bar = self.bar_at(now);
        let fade = ((now - self.bar_fade.0) / if self.bar_fade.1 { 100.0 } else { 500.0 })
            .clamp(0.0, 1.0) as f32;
        let ba = if self.bar_fade.1 { fade } else { 1.0 - fade };
        if self.bar_fade.0 > f64::MIN && self.view.is_none() {
            let rect = [
                40.0 * r,
                (bar[0] - sy) * r,
                (40.0 + COL) * r,
                (bar[0] + bar[1] - sy) * r,
            ];
            // (NXUI: fading in to the right)
            if slide.is_some() {
                nxui_ramp_rev(cv, rect, 0.7 * ba * a)
            } else {
                cv.rect(
                    rect[0],
                    rect[1],
                    rect[2],
                    rect[3],
                    DARK,
                    0.7 * ba * a,
                    false,
                )
            }
        }
        for j in 0..self.items.len() {
            if self.items[j].h >= 0.0 && !self.in_view(j) {
                self.draw_item(cv, j, now, sy, a, h)
            }
        }
        // sticky header: scrolls up to 90 then stays; the bar under it darkens with the scroll (α min(0.5, scroll/90))
        let stick = sy.clamp(0.0, 90.0);
        let cx = 40.0 + w / 2.0;
        // (NXUI: no darkened bar; the rows fade out as they near it)
        if slide.is_some() {
            nxui_fade_top(&mut cv.cmds[clip_from..], (130.0 - stick) * r, r)
        } else {
            cv.rect(
                40.0 * r,
                0.0,
                (40.0 + COL) * r,
                (130.0 - stick) * r,
                DARK,
                (sy / 90.0).clamp(0.0, 0.5) * a,
                false,
            )
        }
        let [t0, t1, t2] = self.title.clone();
        if let Some(t) = self.text(Face::Light, &t0, 20.0, h, None) {
            self.put(cv, t, cx, 40.0 - stick, 0.5, WHITE, a, r)
        }
        if let Some(t) = self.text(Face::Light, &t1, 14.0, h, None) {
            self.put(cv, t, cx, 60.0 - stick, 0.5, PINK, a, r)
        }
        // search box: centred text (placeholder when empty) with the search icon left of it; flashes pink when nothing matched
        if !self.login_only && a > 0.0 {
            crate::text_edit::text_box(
                [40.0, 85.0 - stick, 40.0 + COL, 117.0 - stick],
                r,
                &self.search,
                false,
            )
        }
        let (q, placeholder) = if self.search.is_empty() {
            (t2, true)
        } else {
            (self.search.clone(), false)
        };
        let k = 1.0 - ((now - self.search_shake) / 500.0).clamp(0.0, 1.0) as f32;
        let qcol = [0, 1, 2].map(|c| (255.0 + (PINK[c] as f32 - 255.0) * k) as u8);
        let [ta, ia] = self.search_tilt.map(|t| t * k);
        if let Some(t) = self.text(Face::Light, &q, 18.0, h, None) {
            let tw = t.w as f32 / r;
            self.put_rot(
                cv,
                t,
                cx + 9.0,
                100.0 - stick,
                0.5,
                qcol,
                a * if placeholder { 0.6 } else { 1.0 },
                r,
                ta,
            );
            if let Some(ic) = self.text(Face::Awesome, "\u{f002}", 20.0, h, None) {
                self.put_rot(cv, ic, cx - tw / 2.0, 101.8 - stick, 0.5, qcol, a, r, ia)
            }
        }
        let list = self.drop.map(|o| o.0).or(self.drop_close.map(|c| c.0));
        if let Some(d) = list.filter(|&d| !self.in_view(d)) {
            self.draw_drop_list(cv, d, now, sy, a, h)
        }
        // scrollbar: 6 wide, 8 from the column's right edge, white α0.5 (shown while the column scrolls)
        scrollbar(cv, 40.0 + w, sy, smax, a, r);
        // the column is clipped to x ∈ [40, 40 + w]
        clip(&mut cv.cmds[clip_from..], 40.0 * r, (40.0 + w) * r);
        // sidebar: opaque (8,8,8) clipped to its width; one 40-high button per section, centred vertically
        let side_from = cv.cmds.len();
        // login-only: the tabs' layer is at alpha 0, and their area (this background with it) isn't drawn at all
        // (NXUI: a 1 -> 0.75 gradient to the right instead, over what's behind blurred as it widens to show the names)
        if !self.login_only && slide.is_some() && self.side > 40.0 {
            crate::extras::nxui::blur_behind(
                cv,
                [0.0, 0.0, self.side * r, h],
                a * ((self.side - 40.0) / 100.0).clamp(0.0, 1.0),
            )
        }
        if !self.login_only {
            if slide.is_some() {
                nxui_ramp2(cv, [0.0, 0.0, self.side * r, h], 1.0, 0.75, a)
            } else {
                cv.rect(0.0, 0.0, 140.0 * r, h, DARK, a, false)
            }
        }
        let side_a = if self.login_only {
            0.0
        } else {
            (a * 4.0).min(1.0)
        };
        let secs = self.sections();
        let (top, pitch) = side_rows(secs.len());
        let (mx, my) = (self.prev_mouse.0 / r, self.prev_mouse.1 / r);
        for (k, &s) in secs.iter().enumerate() {
            let y = top + k as f32 * pitch;
            let on = self.active == Some(s);
            let ever = self.active_t[s] > f64::MIN;
            let t =
                ((now - self.active_t[s]) / if on { 100.0 } else { 300.0 }).clamp(0.0, 1.0) as f32;
            let bg = if on {
                0.01 + 0.99 * t
            } else if ever {
                1.0 - 0.99 * t
            } else {
                0.01
            };
            Self::rect(
                cv,
                0.0,
                y,
                140.0,
                y + pitch,
                [8; 3],
                bg * 191.0 / 255.0 * side_a,
                r,
            );
            // pink bar on the sidebar's right edge (OutCubic 300)
            let t7 =
                1.0 - (1.0 - ((now - self.active_t[s]) / 300.0).clamp(0.0, 1.0) as f32).powi(3);
            let pa = if on {
                t7
            } else if ever {
                1.0 - t7
            } else {
                0.0
            };
            Self::rect(
                cv,
                self.side - 4.0,
                y,
                self.side,
                y + pitch,
                PINK,
                pa * side_a,
                r,
            );
            let hovered = self.open && mx < self.side && (y..y + pitch).contains(&my);
            let dim = if self.items[s].h < 0.0 { 0.2 } else { 1.0 };
            let Kind::Section { icon } = self.items[s].kind else {
                continue;
            };
            if let Some(g) = self.text(Face::Awesome, &icon.to_string(), 18.0, h, None) {
                let (gw, gh) = (g.w as f32 / r, g.h as f32 / r);
                self.put(
                    cv,
                    g,
                    20.0 - gw / 2.0,
                    y + pitch / 2.0 - gh / 2.0,
                    0.0,
                    if on || hovered { WHITE } else { [153; 3] },
                    side_a * dim,
                    r,
                )
            }
            let label = self.items[s].label.clone();
            if let Some(g) = self.text(Face::Light, &label, 14.0, h, None) {
                let gh = g.h as f32 / r;
                self.put(
                    cv,
                    g,
                    45.0,
                    y + pitch / 2.0 - gh / 2.0,
                    0.0,
                    WHITE,
                    side_a * dim,
                    r,
                )
            }
        }
        clip(&mut cv.cmds[side_from..], 0.0, self.side * r);
        if slide.is_none() {
            self.back.draw(cv, now, a)
        }
        if let Some(p) = slide {
            nxui_slide(
                cv,
                [slide_from, clip_from, side_from],
                p,
                314.0 * r,
                self.side * r,
            );
            self.w = real_w;
        }
        self.draw_view(cv, now, a);
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

/// The sidebar's (top, pitch) for `n` section buttons, centred vertically: stable's 40-high buttons, squeezed into stable's own
/// nine-tab span (y 60-420, clear of the back button) when osmium's extra sections make more.
fn side_rows(n: usize) -> (f32, f32) {
    let pitch = if n > 9 { 360.0 / n as f32 } else { 40.0 };
    (240.0 - n as f32 * pitch / 2.0, pitch)
}

/// A scroll area's scrollbar: 6 wide, 8 from its right edge `right`, white α0.5, while there is something to scroll (virtual units).
fn scrollbar(cv: &mut Canvas, right: f32, pos: f32, max: f32, a: f32, r: f32) {
    if max <= 0.0 {
        return;
    }
    let bh = (480.0 / (max + 480.0) * 480.0 - 4.0).max(14.0);
    let by = 2.0 + (pos.clamp(0.0, max) / max) * (480.0 - bh - 4.0);
    if crate::extras::nxui::on() {
        return nxui_pill(cv, right, by, bh, a, r);
    }
    Options::rect(cv, right - 8.0, by, right - 2.0, by + bh, WHITE, 0.5 * a, r);
}

/// Trim axis-aligned quads / rectangles to x ∈ [x0, x1] (stable clips the column and the sidebar to their containers).
/// `drop_row` for option `k` of `n`: opened `age` ms ago (frozen at the close), closed `closed` ms ago.
pub(crate) fn drop_row_motion(
    k: usize,
    n: usize,
    age: f64,
    closed: Option<f64>,
) -> Option<(f32, f32)> {
    let stagger = (100.0 / n as f64).round().clamp(1.0, 10.0);
    let t0 = k as f64 * stagger;
    let dur = if k > 0 { 200.0 } else { 0.0 } + t0;
    let p = if dur <= 0.0 {
        1.0
    } else {
        let x = (age / dur).clamp(0.0, 1.0) - 1.0;
        (1.0 - x * x).sqrt()
    } as f32;
    let (y, a) = (
        16.5 * (k as f32 + 1.0) * p,
        ease_out(((age - t0) / 200.0) as f32),
    );
    let Some(dt) = closed else {
        return Some((y, a));
    };
    let k = k as f64;
    let pm = ((dt / (200.0 + 10.0 * k)).clamp(0.0, 1.0) as f32).powi(2);
    let pa = (dt / (100.0 + 10.0 * k)).clamp(0.0, 1.0) as f32;
    (pa < 1.0).then_some((y * (1.0 - pm), a * (1.0 - pa)))
}

/// GDI rounded-rect radius of the dropdown boxes: 5 × H/768 px, in virtual units
pub(crate) const RAD: f32 = 5.0 * 480.0 / 768.0;

/// The strip between `rect` (screen px) inset by `d0` and by `d1` px (negative: outside it).
fn band(
    cv: &mut Canvas,
    [x0, y0, x1, y1]: [f32; 4],
    rad: [f32; 4],
    d0: f32,
    d1: f32,
    col: [u8; 3],
    alpha: f32,
) {
    let at = |d: f32| {
        ring(
            x0 + d,
            y0 + d,
            x1 - d,
            y1 - d,
            rad.map(|v| (v - d).max(0.0)),
        )
    };
    let (o, i) = (at(d0), at(d1));
    let n = o.len();
    let pts = (0..n)
        .flat_map(|k| {
            let j = (k + 1) % n;
            [o[k], o[j], i[k], i[k], o[j], i[j]]
        })
        .collect();
    cv.cmds.push(Cmd::Tris {
        pts,
        rgb: col.map(f32::from),
        alpha,
        additive: false,
    });
}

/// An antialiased edge at inset `d` of `rect`: three strips across the pixel around it, fading outwards (`out`) or inwards. An edge on a
/// pixel boundary stays crisp (the strips end just short of the neighbouring pixel centres).
fn soft_edge(
    cv: &mut Canvas,
    rect: [f32; 4],
    rad: [f32; 4],
    d: f32,
    out: bool,
    col: [u8; 3],
    alpha: f32,
) {
    for k in 0..3 {
        let (a, b) = (
            -0.49 + 0.98 * k as f32 / 3.0,
            -0.49 + 0.98 * (k + 1) as f32 / 3.0,
        );
        let cover = (k as f32 + 0.5) / 3.0;
        band(
            cv,
            rect,
            rad,
            d + a,
            d + b,
            col,
            alpha * if out { cover } else { 1.0 - cover },
        );
    }
}

/// Filled rect (virtual units) with corner radii [top-left, top-right, bottom-right, bottom-left] (path: W = TR, X = BR, Y = BL, Z = TL),
/// its edge antialiased.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rrect(
    cv: &mut Canvas,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    rad: [f32; 4],
    col: [u8; 3],
    alpha: f32,
    r: f32,
) {
    if alpha <= 0.0 {
        return;
    }
    let (rect, rad) = ([x0 * r, y0 * r, x1 * r, y1 * r], rad.map(|v| v * r));
    let ring = ring(
        rect[0] + 0.49,
        rect[1] + 0.49,
        rect[2] - 0.49,
        rect[3] - 0.49,
        rad.map(|v| (v - 0.49).max(0.0)),
    );
    let c = ((x0 + x1) * r / 2.0, (y0 + y1) * r / 2.0);
    let pts = (0..ring.len())
        .flat_map(|i| [c, ring[i], ring[(i + 1) % ring.len()]])
        .collect();
    cv.cmds.push(Cmd::Tris {
        pts,
        rgb: col.map(f32::from),
        alpha,
        additive: false,
    });
    soft_edge(cv, rect, rad, 0.0, true, col, alpha);
}

/// `rrect`'s outline, `px` screen pixels wide (inside the rect), antialiased.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rrect_line(
    cv: &mut Canvas,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    rad: [f32; 4],
    px: f32,
    col: [u8; 3],
    alpha: f32,
    r: f32,
) {
    if alpha <= 0.0 {
        return;
    }
    let (rect, rad) = ([x0 * r, y0 * r, x1 * r, y1 * r], rad.map(|v| v * r));
    soft_edge(cv, rect, rad, 0.0, true, col, alpha);
    if px > 0.98 {
        band(cv, rect, rad, 0.49, px - 0.49, col, alpha)
    }
    soft_edge(cv, rect, rad, px, false, col, alpha);
}

/// Rounded-rect outline points (screen px), clockwise from the top-left corner, 7 per corner.
fn ring(x0: f32, y0: f32, x1: f32, y1: f32, rad: [f32; 4]) -> Vec<(f32, f32)> {
    let m = ((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
    // corner centres and start angles, clockwise from the top-left
    let corners = [
        (x0, y0, 1.0, 1.0, 180.0f32),
        (x1, y0, -1.0, 1.0, 270.0),
        (x1, y1, -1.0, -1.0, 0.0),
        (x0, y1, 1.0, -1.0, 90.0),
    ];
    let mut ring = vec![];
    for (i, &(cx, cy, sx, sy, a0)) in corners.iter().enumerate() {
        let rr = rad[i].min(m).max(0.0);
        let (ox, oy) = (cx + sx * rr, cy + sy * rr);
        for s in 0..=6 {
            let t = (a0 + 90.0 * s as f32 / 6.0).to_radians();
            ring.push((ox + rr * t.cos(), oy + rr * t.sin()))
        }
    }
    ring
}

fn clip(cmds: &mut [Cmd], x0: f32, x1: f32) {
    for c in cmds.iter_mut() {
        match c {
            Cmd::Sprite {
                cx,
                w,
                uv,
                alpha,
                ang,
                ..
            } if *ang == 0.0 => {
                let (l, rr) = (*cx - *w / 2.0, *cx + *w / 2.0);
                let (nl, nr) = (l.max(x0), rr.min(x1));
                if nr <= nl {
                    *alpha = 0.0;
                    continue;
                }
                let du = uv[2] - uv[0];
                (uv[0], uv[2]) = (uv[0] + du * (nl - l) / *w, uv[0] + du * (nr - l) / *w);
                (*cx, *w) = ((nl + nr) / 2.0, nr - nl);
            }
            Cmd::Tris { pts, .. } => {
                for p in pts.iter_mut() {
                    p.0 = p.0.clamp(x0, x1)
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    /// A cfg saved while the option was still called NXUX keeps its setting, and saves again.
    #[test]
    fn old_nxux_setting_carries_over() {
        let dir = std::env::temp_dir().join(format!("osm-nxui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("osu!.cfg"), "Nxux = 1\r\n").unwrap();
        let c = crate::options::Cfg::load(&dir);
        assert!(c.bool("Nxui", false));
        c.save(Default::default()).unwrap();
        assert!(crate::options::Cfg::load(&dir).bool("Nxui", false));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    use super::{drop_row_motion, Canvas, Cmd, Face, Image, In, Kind, Options, Scroll, WHITE};
    use std::sync::Arc;

    #[test]
    fn songs_folder_follows_beatmap_directory() {
        let dir = std::env::temp_dir().join(format!("osm-songs-folder-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Maps")).unwrap();
        let mut c = super::Cfg {
            dir: dir.clone(),
            ..Default::default()
        };
        assert_eq!(c.songs_folder(), dir.join("Songs"));
        // relative to the cfg's folder, a trailing separator dropped; an absolute one as it is
        c.set("BeatmapDirectory", "Maps/".into());
        assert_eq!(c.songs_folder(), dir.join("Maps"));
        c.set(
            "BeatmapDirectory",
            dir.join("Maps").to_string_lossy().into_owned(),
        );
        assert_eq!(c.songs_folder(), dir.join("Maps"));
        // a folder that isn't there: back to the default, as stable sets it
        c.set("BeatmapDirectory", "Gone".into());
        assert_eq!(
            (c.songs_folder(), c.str("BeatmapDirectory")),
            (dir.join("Songs"), Some("Songs"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn my_pc_sucks_turns_settings_off_for_the_session_only() {
        let d = std::env::temp_dir().join(format!("osm-mpcs-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let user = d.join(format!("osu!.{}.cfg", super::user_name()));
        std::fs::write(
            &user,
            "MyPcSucks = 1\r\nSnakingSliders = 1\r\nHitLighting = 1\r\n",
        )
        .unwrap();
        let mut c = super::Cfg::load(&d);
        assert!(
            !c.bool("SnakingSliders", true)
                && !c.bool("HitLighting", true)
                && !c.bool("ComboBurst", true)
        );
        // the options panel can turn one back on for the session
        c.set("SnakingSliders", "1".into());
        assert!(c.bool("SnakingSliders", false));
        // the file keeps what it had (stable saves the original settings)
        c.set("HitLighting", "0".into());
        c.save(Default::default()).unwrap();
        let saved = std::fs::read_to_string(&user).unwrap();
        assert!(
            saved.contains("HitLighting = 1")
                && saved.contains("SnakingSliders = 1")
                && !saved.contains("ComboBurst")
        );
        // only an integer 1 counts
        std::fs::write(&user, "MyPcSucks = true\r\n").unwrap();
        assert!(super::Cfg::load(&d).bool("SnakingSliders", true));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cfg_round_trip() {
        let dir = std::env::temp_dir().join(format!("osm-cfg-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let user = format!("osu!.{}.cfg", super::user_name());
        std::fs::write(
            dir.join("osu!.cfg"),
            "h_osu!.exe = abc\r\n_ReleaseStream = Stable40\r\n",
        )
        .unwrap();
        std::fs::write(
            dir.join(&user),
            "# osu! configuration for x\r\n\r\nFullscreen = 0\r\nWidth = 2560\r\n",
        )
        .unwrap();
        let mut c = super::Cfg::load(&dir);
        c.set("Fullscreen", "1".into());
        c.set("NewKey", "v".into());
        c.save(["for {0}".into(), "on {0}".into(), "a".into(), "b".into()])
            .unwrap();
        let u = std::fs::read_to_string(dir.join(&user)).unwrap();
        assert!(
            u.starts_with("# for ")
                && u.contains(
                    "\r\n\r\n# a\r\n# b\r\n\r\nFullscreen = 1\r\nWidth = 2560\r\nNewKey = v\r\n"
                ),
            "{u}"
        );
        assert!(!u.contains("_ReleaseStream"));
        assert_eq!(
            std::fs::read_to_string(dir.join("osu!.cfg")).unwrap(),
            "h_osu!.exe = abc\r\n_ReleaseStream = Stable40\r\n"
        );
        assert!(super::Cfg::load(&dir).bool("Fullscreen", false));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    use osm_assets::{Resources, SkinLookup};

    /// The sign-in panel after the intro shows only General > Sign In and takes no search typing; a normal open shows everything again.
    #[test]
    fn login_only_shows_the_sign_in_section() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let step = |o: &mut Options, t: f64, typed: &str| {
            o.update(
                t,
                &In {
                    mouse: (600.0, 300.0),
                    left: false,
                    wheel: 0.0,
                    edits: &[crate::text_edit::Edit::typed(typed)],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                (1280, 720),
            );
        };
        o.open_login(0.0);
        step(&mut o, 16.0, "x");
        let shown = o.items.iter().filter(|it| it.h >= 0.0).count();
        assert!(shown > 3 && shown < 10, "{shown}");
        assert!(
            o.search.is_empty()
                && o.items
                    .iter()
                    .any(|it| it.h >= 0.0 && matches!(it.kind, Kind::Field { .. }))
        );
        o.open(32.0);
        step(&mut o, 48.0, "");
        assert!(o.items.iter().filter(|it| it.h >= 0.0).count() > 50);
    }

    /// Offline: Sign In is only a name box; Enter makes it the player's name (no sign-in request) and closes the panel; no Online section.
    #[test]
    fn offline_sign_in_names_the_player() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        o.offline = true;
        o.apply_language("en");
        assert!(!o.items.iter().any(|it| it
            .terms
            .iter()
            .any(|t| t == "Options_TabOnline" || t == "Options_Password")));
        o.fields[0].clear();
        o.open_login(0.0);
        let edits = [
            crate::text_edit::Edit::typed(" Tester "),
            crate::text_edit::Edit::key(crate::text_edit::Key::Enter),
        ];
        o.update(
            16.0,
            &In {
                mouse: (600.0, 300.0),
                left: false,
                wheel: 0.0,
                edits: &edits,
                escape: false,
                left_key: false,
                right_key: false,
            },
            (1280, 720),
        );
        assert_eq!(o.take_login(), None);
        assert_eq!(
            (o.cfg.str("Username"), o.has_login()),
            (Some("Tester"), false)
        );
        assert_eq!(*crate::bancho::OFFLINE_NAME.read().unwrap(), "Tester");
        o.update(
            32.0,
            &In {
                mouse: (600.0, 300.0),
                left: false,
                wheel: 0.0,
                edits: &[],
                escape: false,
                left_key: false,
                right_key: false,
            },
            (1280, 720),
        );
        assert!(!o.is_open());
    }

    /// The intro track button is only there with a Triangles intro (osmium's own; none with LEGACY).
    #[test]
    fn intro_track_button_comes_with_a_triangles_intro() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let has = |o: &Options| {
            o.items
                .iter()
                .any(|i| i.terms.iter().any(|t| t == "intro:song"))
        };
        for (intro, shown) in [
            ("Circles", false),
            ("Welcome", false),
            ("Triangles", true),
            ("Triangles Reloaded", true),
        ] {
            o.cfg.set("IntroSequence", intro.into());
            o.rebuild();
            assert_eq!(has(&o), shown && crate::extras::enabled(), "{intro}");
        }
    }

    /// osmium!-only options outside the Special section get the star, stable's options and the Special section's don't.
    #[test]
    fn osmium_only_options_are_starred() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let o = Options::new(&inst, &skin, &b);
        let starred = |key: &str| {
            o.items.iter().any(|i| i.special && matches!(&i.kind, Kind::Check { key: k, .. } | Kind::Slider { key: k, .. } | Kind::Drop { key: k, .. } if *k == key))
        };
        assert!(!starred("SnakingSliders") && !starred("RenderFps"));
        assert_eq!(starred("SnakingOutSliders"), crate::extras::enabled());
        assert_eq!(starred("VolumeInactive"), crate::extras::enabled());
        assert_eq!(starred("PreviewSpeedMods"), crate::extras::enabled());
        assert!(!starred("Instafade"));
    }

    /// The sign-in boxes: typing goes to the focused one, Enter hands over the username and the password's MD5 and empties the
    /// password box; the spinner replaces the form, and signing in shows who is signed in.
    #[test]
    fn sign_in_form_hands_over_the_password_md5() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        o.logout();
        let key = |o: &mut Options, t: f64, e: crate::text_edit::Edit| {
            o.update(
                t,
                &In {
                    mouse: (600.0, 300.0),
                    left: false,
                    wheel: 0.0,
                    edits: &[e],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                (1280, 720),
            );
        };
        o.open_login(0.0);
        key(&mut o, 16.0, crate::text_edit::Edit::typed("tester"));
        o.focus_field(Some(1), 20.0, &mut vec![]);
        key(&mut o, 32.0, crate::text_edit::Edit::typed("password"));
        assert!(o.take_login().is_none());
        key(
            &mut o,
            48.0,
            crate::text_edit::Edit::key(crate::text_edit::Key::Enter),
        );
        assert_eq!(
            o.take_login(),
            Some(("tester".into(), "5f4dcc3b5aa765d61d8327deb882cf99".into()))
        );
        assert!(o.fields[1].is_empty() && o.has_login() && o.cfg.str("Username") == Some("tester"));
        // the highlight bar was on the Sign In button: with no row under the mouse after the rebuild it fades out
        let y = o
            .items
            .iter()
            .find(|it| matches!(it.kind, Kind::Button { .. }))
            .map(|it| it.y - o.scroll.pos)
            .unwrap();
        let idle = |o: &mut Options, t: f64| {
            o.update(
                t,
                &In {
                    mouse: (150.0, (y + 5.0) * 1.5),
                    left: false,
                    wheel: 0.0,
                    edits: &[],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                (1280, 720),
            );
        };
        idle(&mut o, 64.0);
        assert!(o.bar_fade.1);
        o.set_login(super::Login::Connecting([255; 3]));
        assert!(
            o.items
                .iter()
                .any(|it| matches!(it.kind, Kind::Spinner { .. }))
                && !o
                    .items
                    .iter()
                    .any(|it| matches!(it.kind, Kind::Field { which: 0 }))
        );
        idle(&mut o, 80.0);
        assert!(o.hover.is_some() || !o.bar_fade.1);
        o.set_login(super::Login::SignedIn("tester".into()));
        assert!(o
            .items
            .iter()
            .any(|it| matches!(it.kind, Kind::Link) && it.label.contains("tester")));
    }

    /// Switching servers keeps each server's sign-in: coming back to one restores its username and password.
    #[test]
    fn server_switch_restores_that_servers_login() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let pw = "5f4dcc3b5aa765d61d8327deb882cf99";
        // signed in on this server ("" in tests), then on another one
        o.cfg.set("Username", "here".into());
        o.remember_login("", pw);
        o.cfg.set("Username", "there".into());
        o.remember_login("other.gg", "");
        o.cfg.set("CredentialEndpoint", "other.gg".into());
        o.load_credentials();
        assert_eq!(
            (o.cfg.str("Username"), o.password.as_deref()),
            (Some("here"), Some(pw))
        );
        assert!(o
            .server_logins()
            .iter()
            .any(|l| l.0 == "other.gg" && l.1 == "there"));
        // signing out drops the entry
        o.logout();
        o.remember_login("", "");
        assert!(!o.server_logins().iter().any(|l| l.0.is_empty()));
    }

    /// The Accounts list: None, each server's account as "server [username]", Add account...; adding one with a ppy.sh server greys
    /// out the rest of the form and shows the notice.
    #[test]
    fn accounts_list_and_ppy_server_greys_the_form() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        o.cfg
            .set("ServerLogins", "nmac.me|tester|;|offline|".into());
        // a second account on the server joins the list; the same one (names compare without case) replaces its entry
        o.cfg.set("Username", "Other".into());
        o.remember_login("nmac.me", "");
        o.cfg.set("Username", "TESTER".into());
        o.remember_login("nmac.me", "");
        o.cfg.set("Username", String::new());
        let (opts, cur) = o.accounts().unwrap();
        assert_eq!(
            opts.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            [
                "None",
                "nmac.me [Other]",
                "nmac.me [TESTER]",
                "Add account..."
            ]
        );
        assert_eq!((opts[1].1.as_str(), cur.as_str()), ("nmac.me|Other", ""));
        // an address that isn't a server's: a notification, no sign-in
        (o.adding, o.fields[4]) = (true, "not a server".into());
        assert!(!o.use_typed_server() && o.take_notice().is_some());
        o.adding = false;
        o.adding = true;
        o.rebuild();
        let off = |o: &Options| {
            o.items
                .iter()
                .find(|it| matches!(it.kind, Kind::Field { which: 0 }))
                .unwrap()
                .off
        };
        let notice = |o: &Options| {
            !o.items
                .iter()
                .find(|it| it.terms.first().is_some_and(|t| t == super::SERVER_NOTICE))
                .unwrap()
                .hidden
        };
        assert!(o
            .items
            .iter()
            .any(|it| matches!(it.kind, Kind::Field { which: 4 })));
        o.fields[4] = "https://osu.ppy.sh/".into();
        o.account_form();
        assert!(off(&o) && notice(&o));
        o.fields[4] = "akatsuki.gg".into();
        o.account_form();
        assert!(!off(&o) && !notice(&o));
    }

    /// Search terms follow stable's: section icon names match, late-filled dropdown options (skins) and the version text don't.
    #[test]
    fn search_terms_match_stables() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let raw = o.l("Options_Input_RawInput");
        let mut find = |q: &str| {
            o.search = q.into();
            o.layout(720.0);
            (
                o.search.clone(),
                o.items
                    .iter()
                    .filter(|it| it.h >= 0.0)
                    .map(|it| it.label.clone())
                    .collect::<Vec<_>>(),
            )
        };
        assert!(find("gamepad").1.contains(&raw));
        assert!(find("version").1.iter().any(|l| l.starts_with("based on")));
        // nothing matches: the box drops characters
        assert_ne!(find("0924.1").0, "0924.1");
    }

    /// A dialog over the panel (key bindings) has the input: using it keeps the panel from its 30 s idle close.
    #[test]
    fn input_to_a_dialog_keeps_the_panel_open() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let away = In {
            mouse: (-1e4, -1e4),
            left: false,
            wheel: 0.0,
            edits: &[],
            escape: false,
            left_key: false,
            right_key: false,
        };
        o.open(0.0);
        let mut t = 0.0;
        while t < 40000.0 {
            t += 100.0;
            o.other_input(t, (t as f32 / 100.0, 10.0), false);
            o.update(t, &away, (1280, 720));
        }
        assert!(o.is_open());
        // nobody touches anything: it closes after 30 s
        while t < 75000.0 {
            t += 100.0;
            o.other_input(t, (0.0, 10.0), false);
            o.update(t, &away, (1280, 720));
        }
        assert!(!o.is_open());
    }

    /// Login-only: the tabs' area isn't drawn (no 140-wide (8,8,8) strip) and doesn't expand under the mouse.
    #[test]
    fn login_only_has_no_tab_strip() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let strip = |o: &mut Options, t: f64| {
            let mut cv = Canvas::new(1280, 720, 0);
            o.draw(&mut cv, t);
            cv.cmds.iter().any(|c| matches!(c, Cmd::Tris { pts, rgb, alpha, .. } if *rgb == super::DARK && pts[0].0 == 0.0 && *alpha > 0.9))
        };
        o.open_login(0.0);
        for i in 1..60 {
            o.update(
                i as f64 * 16.0,
                &In {
                    mouse: (10.0, 300.0),
                    left: false,
                    wheel: 0.0,
                    edits: &[],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                (1280, 720),
            );
        }
        assert_eq!(o.side, 40.0);
        assert!(!strip(&mut o, 960.0));
        o.open(1000.0);
        o.update(
            1016.0,
            &In {
                mouse: (600.0, 300.0),
                left: false,
                wheel: 0.0,
                edits: &[],
                escape: false,
                left_key: false,
                right_key: false,
            },
            (1280, 720),
        );
        assert!(strip(&mut o, 1016.0));
    }

    /// The mod selection's "+" opens the panel with the Add-ons section the active one, whatever was searched.
    #[test]
    fn opens_at_the_addons_section() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() || !crate::extras::addons::supported() {
            return eprintln!("skip: no install / add-ons");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let mut o = Options::new(
            &inst,
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &b,
                hires: true,
            },
            &b,
        );
        o.search = "volume".into();
        o.show_addons_section(0.0);
        for k in 1..120 {
            o.update(
                k as f64 * 16.0,
                &In {
                    mouse: (600.0, 300.0),
                    left: false,
                    wheel: 0.0,
                    edits: &[],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                (1280, 720),
            );
        }
        assert!(o.is_open() && o.search.is_empty());
        assert_eq!(o.active.map(|j| o.items[j].label.as_str()), Some("Add-ons"));
    }

    /// Clicking a sidebar button makes that section the active one once the scroll settles, including the last (Maintenance).
    #[test]
    fn every_sidebar_section_becomes_active_when_clicked() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let (size, r) = ((1280, 720), 720.0 / 480.0);
        let mut t = 0.0;
        let mut step = |o: &mut Options, mouse: (f32, f32), left: bool| {
            t += 16.0;
            o.update(
                t,
                &In {
                    mouse,
                    left,
                    wheel: 0.0,
                    edits: &[],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                size,
            );
        };
        o.set_open(true, 0.0);
        for _ in 0..100 {
            step(&mut o, (600.0, 300.0), false)
        }
        let secs = o.sections();
        let (top, pitch) = super::side_rows(secs.len());
        for (k, &s) in secs.iter().enumerate() {
            let at = (20.0 * r, (top + (k as f32 + 0.5) * pitch) * r);
            step(&mut o, at, false);
            step(&mut o, at, true);
            step(&mut o, at, false);
            for _ in 0..200 {
                step(&mut o, (600.0, 300.0), false)
            }
            assert_eq!(
                o.active,
                Some(s),
                "clicked {} (scroll {} of {})",
                o.items[s].label,
                o.scroll.pos,
                o.scroll.max
            );
        }
    }

    /// Default skin preview: set 0 is the tinted hitcircle + overlay + number in cell 1, then hit50/100/300, cells at (i+1)·244/5;
    /// a click on its row shows the next set.
    #[test]
    fn skin_preview_layout_and_cycle() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let p = super::Preview::new(&skin);
        let xs: Vec<f32> = p.sets[0].iter().map(|s| s.x).collect();
        assert_eq!(xs, [48.0, 48.0, 48.0, 97.0, 146.0, 195.0]);
        assert_eq!(p.sets[0][0].col, [0, 78, 155]);
        assert!(p.sets[0].iter().all(|s| s.scale > 0.0 && s.scale <= 1.0));
        assert_eq!(p.sets[2].len(), 6);
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let mut o = Options::new(&inst, &skin, &b);
        let j = o
            .items
            .iter()
            .position(|it| matches!(it.kind, Kind::SkinPreview))
            .unwrap();
        assert!(matches!(
            o.items[j + 1].kind,
            Kind::Drop { key: "Skin", .. }
        ));
        o.click(super::Press::Row(j), (200.0, 0.0), 10.0, &mut vec![]);
        assert_eq!(o.preview.set, 1);
        assert_eq!(o.preview.shown.len(), 2);
    }

    /// A setting this device can't use is greyed out: its clicks do nothing, and drawing tints it grey; it comes back when allowed again.
    #[test]
    fn unavailable_settings_are_greyed_out() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let mut o = Options::new(&inst, &skin, &b);
        let j = o
            .items
            .iter()
            .position(|it| {
                matches!(
                    it.kind,
                    Kind::Check {
                        key: "RawInput",
                        ..
                    }
                )
            })
            .unwrap();
        o.set_unavailable(&["RawInput"]);
        assert!(o.items[j].off && o.items.iter().filter(|it| it.off).count() == 1);
        o.click(super::Press::Row(j), (200.0, 0.0), 10.0, &mut vec![]);
        assert!(!o.cfg.bool("RawInput", false));
        let mut cv = Canvas::new(800, 600, 0);
        o.draw_item(&mut cv, j, 0.0, o.items[j].y, 1.0, 600.0);
        assert!(cv
            .cmds
            .iter()
            .any(|c| matches!(c, Cmd::Sprite { tint, .. } if tint[0] < 0.51)));
        o.set_unavailable(&[]);
        o.click(super::Press::Row(j), (200.0, 0.0), 10.0, &mut vec![]);
        assert!(o.cfg.bool("RawInput", false));
    }

    /// The open list is on top: hovering one of its options keeps the hover (highlight, tooltip) on the dropdown, not the row behind.
    #[test]
    fn open_dropdown_hides_the_rows_behind_it() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let (size, r, h) = ((1280, 720), 720.0 / 480.0, 720.0);
        let mut t = 0.0;
        let mut step = |o: &mut Options, mouse: (f32, f32), left: bool| {
            t += 16.0;
            o.update(
                t,
                &In {
                    mouse,
                    left,
                    wheel: 0.0,
                    edits: &[],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                size,
            );
            t
        };
        o.set_open(true, 0.0);
        for _ in 0..100 {
            step(&mut o, (600.0, 300.0), false);
        }
        let d = (0..o.items.len())
            .find(|&j| {
                matches!(&o.items[j].kind, Kind::Drop { opts, .. } if opts.len() >= 4)
                    && o.items[j].h >= 0.0
            })
            .unwrap();
        o.drop = Some((d, 0.0));
        let (x0, y0, lw) = o.drop_geom(d, h);
        let n = match &o.items[d].kind {
            Kind::Drop { opts, .. } => opts.len(),
            _ => unreachable!(),
        };
        let now = step(&mut o, (600.0, 300.0), false);
        let (oy, _) = o.drop_row(d, 3, n, now).unwrap();
        let at = ((x0 + lw / 2.0) * r, (y0 - o.scroll.pos + oy + 8.0) * r);
        step(&mut o, at, false);
        assert!(o.drop_hov.is_some());
        assert_eq!(o.hover, Some(d));
    }

    #[test]
    fn a_long_skin_name_shows_its_first_line_only() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let (size, r, h) = ((1280, 720), 720.0 / 480.0, 720.0);
        // the skin dropdown (its key is empty), its current skin a name far too long for one line
        let long = "A very long skin name that cannot possibly fit on one line of the dropdown"
            .to_string();
        let d = (0..o.items.len())
            .find(|&j| matches!(&o.items[j].kind, Kind::Drop { key: "", .. }))
            .unwrap();
        if let Kind::Drop { opts, def, .. } = &mut o.items[d].kind {
            (*opts, *def) = (
                vec![
                    (long.clone(), long.clone()),
                    ("Default".into(), "Default".into()),
                ],
                long.clone(),
            )
        }
        o.set_open(true, 0.0);
        let mut t = 0.0;
        for _ in 0..100 {
            t += 16.0;
            o.update(
                t,
                &In {
                    mouse: (600.0, 300.0),
                    left: false,
                    wheel: 0.0,
                    edits: &[],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                size,
            );
        }
        // scrolled so the dropdown is near the top of the panel
        o.scroll = Scroll {
            pos: o.items[d].y - 120.0,
            vel: 0.0,
            decay: -0.98,
            max: o.items[d].y + 1000.0,
        };
        o.drop = Some((d, t - 1000.0));
        let mut cv = Canvas::new(1280, 720, 0);
        o.draw(&mut cv, t);
        let lw = o.drop_geom(d, h).2;
        let pad = 3.0 * 480.0 / 768.0;
        // header (13 pt, light) and its list row (12 pt, bold: the current one): multi-line images drawn cut to their rectangles
        for (img, max) in [
            (o.text(Face::Light, &long, 13.0, h, Some(lw)).unwrap(), 15.0),
            (
                o.text(Face::Bold, &long, 12.0, h, Some(lw - 12.0 * 480.0 / 768.0))
                    .unwrap(),
                17.0 - 2.0 * pad,
            ),
        ] {
            assert!(img.h as f32 > max * r, "the name wraps to more lines");
            let drawn = cv
                .cmds
                .iter()
                .find_map(|c| match c {
                    Cmd::Sprite {
                        img: i, h: dh, uv, ..
                    } if Arc::ptr_eq(i, &img) => Some((*dh, uv[3])),
                    _ => None,
                })
                .expect("drawn");
            assert!(
                drawn.0 <= (max * r).round() && drawn.1 < 1.0,
                "{drawn:?} for at most {}",
                max * r
            );
        }
    }

    #[test]
    fn limiter_warning_follows_the_frame_limiter() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let i = In {
            mouse: (0.0, 0.0),
            left: false,
            wheel: 0.0,
            edits: &[],
            escape: false,
            left_key: false,
            right_key: false,
        };
        let hidden = |o: &Options| {
            o.items
                .iter()
                .find(|it| it.label == super::LIMITER_WARNING)
                .unwrap()
                .hidden
        };
        o.set_open(true, 0.0);
        for (v, want) in [
            ("Unlimited", false),
            ("Optimal", true),
            ("VSync", true),
            ("Unlimited", false),
            ("PowerSaving", true),
        ] {
            o.cfg.set("FrameSync", v.into());
            o.update(16.0, &i, (1280, 720));
            assert_eq!(hidden(&o), want, "{v}");
        }
    }

    /// A search with no results drops the typed character and tilts the box (±0.5 rad) about each sprite's top centre.
    #[test]
    fn search_without_results_tilts_the_box() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let step = |o: &mut Options, t: f64, typed: &str| {
            o.update(
                t,
                &In {
                    mouse: (600.0, 300.0),
                    left: false,
                    wheel: 0.0,
                    edits: &[crate::text_edit::Edit::typed(typed)],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                (1280, 720),
            )
        };
        o.set_open(true, 0.0);
        step(&mut o, 16.0, "");
        step(&mut o, 32.0, "q");
        step(&mut o, 48.0, "q");
        step(&mut o, 64.0, "");
        assert_eq!(o.search, "q");
        assert!(
            o.search_shake > 0.0
                && o.search_tilt.iter().all(|t| t.abs() <= 0.5)
                && o.search_tilt != [0.0; 2],
            "{:?}",
            o.search_tilt
        );
        // the pivot (x, y) stays put: rotated top-centre corner of the drawn quad == (x, y) · r
        let img = Arc::new(Image {
            w: 40,
            h: 20,
            rgba: vec![0; 40 * 20 * 4],
        });
        let mut cv = Canvas::new(640, 480, 0);
        o.put_rot(&mut cv, img, 100.0, 50.0, 0.5, WHITE, 1.0, 1.0, 0.3);
        let Cmd::Sprite { cx, cy, h, ang, .. } = cv.cmds[0] else {
            panic!()
        };
        let (sn, cs) = ang.sin_cos();
        assert!(
            ((cx + h / 2.0 * sn) - 100.0).abs() < 1e-3 && ((cy - h / 2.0 * cs) - 50.0).abs() < 1e-3
        );
    }

    /// `DragPan`: starts on either axis; the first drag frame samples no speed after a content drag, but does from where a thumb drag
    /// left the mouse; a drag that would start outside the area is refused until the release.
    #[test]
    fn drag_pan_follows_stables_scroll_area() {
        let mut sc = Scroll {
            pos: 100.0,
            vel: 0.0,
            decay: -0.98,
            max: 1000.0,
        };
        let mut d = super::DragPan::default();
        let mut run =
            |d: &mut super::DragPan, sc: &mut Scroll, path: &[(f32, f32)], thumb: bool| {
                d.arm(path[0], true);
                for &m in path {
                    d.update(sc, m, true, true, thumb, 16.0, 1.0)
                }
                d.update(sc, *path.last().unwrap(), false, true, thumb, 16.0, 1.0);
            };
        // sideways only: the drag starts (and takes no speed sample)
        d.arm((10.0, 10.0), true);
        d.update(&mut sc, (11.0, 10.0), true, true, false, 16.0, 1.0);
        assert!(d.dragging() && sc.vel == 0.0 && sc.pos == 100.0);
        d.update(&mut sc, (11.0, 10.0), false, true, false, 16.0, 1.0);
        // after a content drag: none on the next drag's first frame either
        run(&mut d, &mut sc, &[(0.0, 500.0), (0.0, 400.0)], false);
        assert_eq!(sc.vel, 0.0);
        // a thumb drag ending at y 400; the next drag's first frame (y 0) measures from there
        run(&mut d, &mut sc, &[(0.0, 300.0), (0.0, 400.0)], true);
        sc.vel = 0.0;
        d.arm((0.0, 50.0), true);
        d.update(&mut sc, (0.0, 0.0), true, true, false, 16.0, 1.0);
        assert!(
            sc.vel > 0.0,
            "no speed from the thumb drag's last mouse: {}",
            sc.vel
        );
        d.update(&mut sc, (0.0, 0.0), false, true, false, 16.0, 1.0);
        // outside the area when it would start: refused until the release, even back inside
        let pos = sc.pos;
        d.arm((0.0, 0.0), true);
        d.update(&mut sc, (0.0, 5.0), true, false, false, 16.0, 1.0);
        d.update(&mut sc, (0.0, 50.0), true, true, false, 16.0, 1.0);
        assert!(!d.dragging() && sc.pos == pos);
    }

    /// A press held still while the list coasts, then moved: the drag starts from where the list is then, not from the press.
    #[test]
    fn a_drag_starts_where_the_coasting_list_is() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let mut t = 0.0;
        let mut step = |o: &mut Options, mouse: (f32, f32), left: bool| {
            t += 16.0;
            o.update(
                t,
                &In {
                    mouse,
                    left,
                    wheel: 0.0,
                    edits: &[],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                (1280, 720),
            );
        };
        o.set_open(true, 0.0);
        for _ in 0..200 {
            step(&mut o, (300.0, 700.0), false)
        }
        // fling up, release: the list coasts on
        step(&mut o, (300.0, 600.0), true);
        for k in 1..=10 {
            step(&mut o, (300.0, 600.0 - k as f32 * 30.0), true)
        }
        step(&mut o, (300.0, 300.0), false);
        // press while it coasts, hold still, then move 1 px
        step(&mut o, (300.0, 300.0), true);
        for _ in 0..5 {
            step(&mut o, (300.0, 300.0), true)
        }
        let held = o.scroll.pos;
        step(&mut o, (300.0, 299.0), true);
        assert!(
            (o.scroll.pos - held).abs() < 2.0,
            "jumped back: {held} -> {}",
            o.scroll.pos
        );
        step(&mut o, (300.0, 300.0), false);
        for _ in 0..200 {
            step(&mut o, (300.0, 700.0), false)
        }
        // a sideways nudge starts the drag too (either axis leaves the press point): it catches the coasting list
        step(&mut o, (300.0, 600.0), true);
        for k in 1..=10 {
            step(&mut o, (300.0, 600.0 - k as f32 * 30.0), true)
        }
        step(&mut o, (300.0, 300.0), false);
        step(&mut o, (300.0, 300.0), true);
        step(&mut o, (301.0, 300.0), true);
        let caught = o.scroll.pos;
        for _ in 0..5 {
            step(&mut o, (301.0, 300.0), true)
        }
        assert_eq!(o.scroll.pos, caught, "kept coasting during a sideways drag");
    }

    /// Drag-scrolling from a control must not use it; a tap (release within 10 units) does.
    #[test]
    fn controls_click_on_release_and_a_drag_scrolls_instead() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        let size = (1280, 720);
        let r = 720.0 / 480.0;
        let mut t = 0.0;
        let mut step = |o: &mut Options, mouse: (f32, f32), left: bool| {
            t += 16.0;
            o.update(
                t,
                &In {
                    mouse,
                    left,
                    wheel: 0.0,
                    edits: &[],
                    escape: false,
                    left_key: false,
                    right_key: false,
                },
                size,
            );
        };
        o.set_open(true, 0.0);
        for _ in 0..200 {
            step(&mut o, (300.0, 700.0), false)
        }
        // a checkbox and a slider in view
        let on_screen = |o: &Options, j: usize| {
            let y = o.items[j].y - o.scroll.pos;
            y > 150.0 && y < 400.0
        };
        let check = (0..o.items.len())
            .find(|&j| matches!(o.items[j].kind, Kind::Check { .. }) && on_screen(&o, j))
            .unwrap();
        let Kind::Check { key, def } = o.items[check].kind else {
            unreachable!()
        };
        let at = |o: &Options, j: usize| {
            (
                (40.0 + o.items[j].x + 8.0) * r,
                (o.items[j].y - o.scroll.pos + 8.0) * r,
            )
        };
        // drag from the checkbox: scrolls, no toggle
        let (p, before, sy) = (at(&o, check), o.cfg.bool(key, def), o.scroll.pos);
        step(&mut o, p, true);
        for k in 1..=10 {
            step(&mut o, (p.0, p.1 - k as f32 * 10.0 * r), true)
        }
        step(&mut o, (p.0, p.1 - 100.0 * r), false);
        assert_eq!(o.cfg.bool(key, def), before, "drag toggled the checkbox");
        assert!(
            o.scroll.pos > sy + 50.0,
            "drag did not scroll: {} -> {}",
            sy,
            o.scroll.pos
        );
        for _ in 0..200 {
            step(&mut o, (300.0, 700.0), false)
        }
        // tap: toggles on release, not on press
        let check = (0..o.items.len())
            .find(|&j| matches!(o.items[j].kind, Kind::Check { .. }) && on_screen(&o, j))
            .unwrap();
        let Kind::Check { key, def } = o.items[check].kind else {
            unreachable!()
        };
        let (p, before) = (at(&o, check), o.cfg.bool(key, def));
        step(&mut o, p, true);
        assert_eq!(o.cfg.bool(key, def), before, "toggled on press");
        step(&mut o, (p.0 + 3.0, p.1), false);
        assert_ne!(o.cfg.bool(key, def), before, "tap did not toggle");
        // drag-scroll starting on a slider bar leaves its value alone
        let slider = (0..o.items.len())
            .find(|&j| {
                matches!(o.items[j].kind, Kind::Slider { .. })
                    && o.items[j].y > o.scroll.pos + 150.0
            })
            .unwrap();
        o.scroll.pos = o.items[slider].y - 200.0;
        o.scroll.vel = 0.0;
        for _ in 0..5 {
            step(&mut o, (300.0, 700.0), false)
        }
        let (bx, bw) = o.bar_geom(slider, 720.0);
        let p = (
            (bx + bw * 0.3) * r,
            (o.items[slider].y - o.scroll.pos + 8.0) * r,
        );
        let v0 = o.value(slider);
        step(&mut o, p, true);
        for k in 1..=10 {
            step(
                &mut o,
                (p.0 + k as f32 * 0.2, p.1 - k as f32 * 10.0 * r),
                true,
            )
        }
        step(&mut o, (p.0 + 2.0, p.1 - 100.0 * r), false);
        assert_eq!(o.value(slider), v0, "drag-scroll changed the slider");
    }
    /// An add-on row's settings button opens the overlay of its settings (which then take the clicks); greyed out it does nothing.
    #[test]
    fn addon_settings_button_opens_the_overlay() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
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
        let mut o = Options::new(&inst, &skin, &b);
        // two add-on rows (as `addons_section` makes them): one with a setting in its hidden group, one with nothing to set
        let empty = std::collections::HashMap::new();
        let mut t = super::Tree {
            loc: &empty,
            next: &empty,
            items: std::mem::take(&mut o.items),
            sec: None,
            sub: None,
            adv: false,
        };
        t.check_lit("Has settings", "", "Addon.osm-test-a", false);
        let row = t.items.len() - 1;
        t.check_lit("Nothing to set", "", "Addon.osm-test-b", false);
        let grey = t.items.len() - 1;
        t.items[grey].gear = Some(None);
        let s = t.push(Kind::Sub, "Has settings".into(), vec![]);
        t.sub = Some(s);
        t.check_lit("Setting", "", "Addon.osm-test-a.x", false);
        let opt = t.items.len() - 1;
        for it in &mut t.items[s..] {
            it.hidden = true
        }
        t.items[row].gear = Some(Some(s));
        o.items = t.items;
        o.active_t = vec![f64::MIN; o.items.len()];
        let size = (1280, 720);
        let r = 720.0 / 480.0;
        let mut t = 0.0;
        let mut step = |o: &mut Options, mouse: (f32, f32), left: bool, escape: bool| {
            t += 16.0;
            o.update(
                t,
                &In {
                    mouse,
                    left,
                    wheel: 0.0,
                    edits: &[],
                    escape,
                    left_key: false,
                    right_key: false,
                },
                size,
            );
        };
        o.set_open(true, 0.0);
        for _ in 0..100 {
            step(&mut o, (300.0, 700.0), false, false)
        }
        assert!(o.items[opt].h < 0.0, "the setting shows in the panel");
        o.scroll.pos = o.items[row].y - 200.0;
        o.scroll.vel = 0.0;
        for _ in 0..100 {
            step(&mut o, (300.0, 700.0), false, false)
        }
        let tap = |o: &mut Options,
                   step: &mut dyn FnMut(&mut Options, (f32, f32), bool, bool),
                   x: f32,
                   j: usize| {
            let p = (x * r, (o.items[j].y - o.scroll.pos + 6.0) * r);
            step(o, p, false, false);
            step(o, p, true, false);
            step(o, p, false, false);
        };
        let gear = |o: &Options, j: usize| 40.0 + o.items[j].x + super::ELEM - 10.0;
        // the greyed-out button neither opens anything nor toggles the add-on
        let x = gear(&o, grey);
        tap(&mut o, &mut step, x, grey);
        assert!(o.view.is_none() && !o.cfg.bool("Addon.osm-test-b", false));
        let (x, main) = (gear(&o, row), o.scroll.pos);
        tap(&mut o, &mut step, x, row);
        assert!(
            o.view.is_some() && !o.cfg.bool("Addon.osm-test-a", false),
            "the settings button didn't open the overlay"
        );
        for _ in 0..5 {
            step(&mut o, (640.0, 700.0), false, false)
        }
        // the overlay lists the setting, centred on the screen, and its clicks reach it
        assert!(o.items[opt].h >= 0.0 && o.items[opt].y < 480.0);
        let x = 40.0 + o.items[opt].x + 8.0;
        assert!((x - 640.0 / r).abs() < super::COL / 2.0);
        tap(&mut o, &mut step, x, opt);
        assert!(o.cfg.bool("Addon.osm-test-a.x", false));
        // Esc closes it: the panel is back where it was
        step(&mut o, (640.0, 700.0), false, true);
        assert!(o.view.is_none() && o.scroll.pos == main && o.open);
    }

    #[test]
    fn dropdown_rows_open_below_the_header_and_close_back() {
        // open: row k ends 16.5·(k+1) below the header, fully faded in
        let (y, a) = drop_row_motion(2, 4, 1000.0, None).unwrap();
        assert!((y - 49.5).abs() < 1e-3 && a > 0.99, "{y} {a}");
        // row 0 is placed at once but fades in
        assert_eq!(drop_row_motion(0, 4, 0.0, None).unwrap(), (16.5, 0.0));
        // closing: moves back up and fades; gone after 100 + 10k ms
        let (y, a) = drop_row_motion(2, 4, 1000.0, Some(60.0)).unwrap();
        assert!(y < 49.5 && y > 0.0 && a < 1.0 && a > 0.0, "{y} {a}");
        assert!(drop_row_motion(2, 4, 1000.0, Some(120.0)).is_none());
    }
    #[test]
    fn wheel_scroll_comes_to_rest_at_its_target() {
        let mut s = Scroll {
            pos: 0.0,
            vel: 0.0,
            decay: -0.98,
            max: 1000.0,
        };
        s.go(100.0, 0.0);
        for _ in 0..600 {
            s.step(1000.0 / 60.0)
        }
        assert!((s.pos - 100.0).abs() < 1.0, "{}", s.pos);
        // past the end: pulled back elastically
        let mut s = Scroll {
            pos: -100.0,
            vel: 0.0,
            decay: -0.98,
            max: 1000.0,
        };
        for _ in 0..600 {
            s.step(1000.0 / 60.0)
        }
        assert!(s.pos.abs() < 0.5, "{}", s.pos);
    }
}
