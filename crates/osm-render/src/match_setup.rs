//! Multiplayer match setup (stable's `MatchSetup` mode). Virtual units, 480 high; W = the widescreen width, k = W / 640 (stable's
//! `WidthWidescreenRatio`):
//! - a black band (0, 0) to (W, 52): "Match Setup" 30 pt at (0, 0), "You are the host!" / "You are a player." 16 pt at (4, 26).
//! - "Current Players (used/open)" 18 pt at (21k, 60); the slots in a scroll area (2, 85) 285k × 200, one per 25: the lock / boot /
//!   crown icon Centre at (21k, 10), the status block (33k) 5 × 20, the row (41k) 230k × 20 (white alpha 50, 0.2 → 0.4 on hover over
//!   60 ms, coloured by its status), the name 18 pt at (42k), its rank 12 pt right-aligned to 271k, its free mods (half size) from
//!   (170k, 10).
//! - right side: "Game Name" 18 pt at (W − 335, 62) with Change Password... (host) at (W − 226, 62), the name box at (W − 330, 85);
//!   "Beatmap" at (W − 335, 112) with Change... (host) at (W − 256, 112), the map's panel at (W − 340, 165); "Mods" at (W − 335, 196)
//!   with Change... at (W − 288, 196) and Free Mods (host) at (W − 200, 196), the match's mods from (W − 310, 235); Team Mode: /
//!   Win Condition: 12 pt bold right-aligned at (W − 115, 220 / 240) with their dropdowns at (W − 110, ...), 90 wide; in tag modes
//!   Combo Colour: at (W − 115, 260) with its colour picker at (W − 110, 260), 60 wide, opening upwards.
//! - Leave Match (W/2 − 310k, 285) and Ready! (W/2 + 10k, 285), 300k × 30.
use crate::dialog::button_caps;
use crate::draw::{Canvas, Cmd};
use crate::lobby::{Button, Forms, TextBox, UserInfo, SCORINGS, TEAM_TYPES};
use crate::multi::{slot, Match, SLOTS};
use crate::options::{Drag, Scroll};
use crate::skinned::{ease_out, sprite, Sp};
use crate::text_edit::Edit;
use crate::widgets::{put, Checkbox, Dropdown, Texts};
use osm_assets::{Resources, SkinLookup};
use std::{collections::HashMap, sync::Arc};

const WHITE: [u8; 3] = [255; 3];
const YELLOW_GREEN: [u8; 3] = [154, 205, 50];
const ORANGE_RED: [u8; 3] = [255, 69, 0];
const LIGHT_BLUE: [u8; 3] = [173, 216, 230];
const LIGHT_GRAY: [u8; 3] = [211; 3];
/// The tag combo colours (value, the colour its row is darkened from): orange-red, blue-violet, yellow-green, yellow, light pink (its
/// row peach-puff, as stable's).
const TAG_COLOURS: [([u8; 3], [u8; 3]); 5] = [
    ([255, 69, 0], [255, 69, 0]),
    ([138, 43, 226], [138, 43, 226]),
    ([154, 205, 50], [154, 205, 50]),
    ([255, 255, 0], [255, 255, 0]),
    ([255, 182, 193], [255, 218, 185]),
];

/// What match setup asks of the game.
#[derive(Debug, PartialEq)]
pub enum Act {
    None,
    /// Leave Match, or Esc a second time
    Leave,
    /// the first Esc ("Hit 'Escape' once more to leave this match.")
    EscapeOnce,
    Ready,
    /// a slot's row / lock / status block was clicked
    Slot(usize),
    Lock(usize),
    Team,
    /// the host committed a new game name
    Name(String),
    TeamType(u8),
    Scoring(u8),
    FreeMods(bool),
    /// the tag combo colour picked (None: Default)
    TagColour(Option<[u8; 3]>),
    ChangePassword,
    ChangeBeatmap,
    ChangeMods,
    /// the Change Password dialog closed with this text
    NewPassword(String),
    /// the map panel of a missing map was clicked
    Download,
    /// the pause button (top right): the music pauses / resumes
    Pause,
    /// the own user panel (top centre)
    User,
}

/// One frame's input (as the lobby's).
pub use crate::lobby::In;

/// A mod display (`showMods`): the mods shown since `at`, and the old ones falling away since `gone.1`.
struct ModShow {
    mods: i32,
    at: f64,
    gone: Option<(i32, f64)>,
}

/// The map's panel: title line, second line, background colour, since (it slides in from x + 300 over 500 ms).
/// The map's panel: song select's panel as a single item (stable's `BeatmapTreeItem`, `SingleItem`), CentreLeft at (W − 40, 165) sliding to
/// (W − 340, 165) over 500 ms (ease out). The whole panel fades in over 200 ms; with a map here it shows its extras (state 2: difficulty
/// name, mode / grade icons fading in over 300, the stars), else only the title and " // " + the reason (an empty artist).
struct Panel {
    title: String,
    artist: String,
    version: String,
    artist_bold: bool,
    /// the map, when it's here (stars, grade, thumbnail, the tooltip's facts)
    map: Option<crate::select::Diff>,
    /// the mode icon (the match's mode unless the map is another mode's)
    mode: usize,
    /// the colour shown until it's first hovered, the one a hover starts from and returns to (the item's `BackgroundColour`), the
    /// hover's colour (none: no hover effect)
    colour: [u8; 4],
    unselected: [u8; 4],
    hover: Option<[u8; 3]>,
    touched: bool,
    at: f64,
    clickable: bool,
    /// the thumbnail (`Data/bt/<set>l.jpg`): when it started being drawn and when it loaded
    thumb: Option<Arc<osm_assets::Image>>,
    thumb_t: [f64; 2],
    thumb_asked: bool,
}

/// What the map's panel shows (`UpdateSong`).
pub enum SongPanel<'a> {
    /// the host is picking a map
    Changing,
    /// not here (`known`: an older version is; `has_id`: it can be downloaded)
    Missing {
        name: &'a str,
        known: bool,
        has_id: bool,
    },
    Found(&'a crate::select::Diff),
}

/// The panel's skin parts (`BeatmapTreeItem.LoadSkinElements`).
struct TreeTex {
    bg: Option<Sp>,
    star: Option<Sp>,
    modes: [Option<Sp>; 4],
    ranks: HashMap<u8, Sp>,
    text: [f32; 3],
}

impl TreeTex {
    fn new(skin: &SkinLookup) -> Self {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let ini = osm_assets::skin::SkinIni::load(skin.skin_dir.as_deref());
        Self {
            bg: get("menu-button-background"),
            star: get("star"),
            modes: ["osu", "taiko", "fruits", "mania"].map(|m| {
                skin.find_in(&format!("mode-{m}-small"), osm_assets::Source::Builtin)
                    .map(|f| Sp {
                        img: Arc::new(f.img),
                        scale: f.scale,
                    })
            }),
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
            text: ini
                .colour("SongSelectInactiveText")
                .map_or([255.0; 3], |(r, g, b)| [r as f32, g as f32, b as f32]),
        }
    }
}

const ORANGE: [u8; 4] = [233, 104, 0, 240];
const PINK: [u8; 4] = [235, 73, 153, 240];

pub struct MatchSetup {
    texts: Texts,
    caps: Option<(Sp, Sp, Sp)>,
    boxes: (Option<Sp>, Option<Sp>),
    icons: HashMap<&'static str, Sp>,
    mod_icons: Vec<(i32, Sp)>,
    l: HashMap<&'static str, String>,
    start: Button,
    leave: Button,
    password: Button,
    beatmap: Button,
    mods: Button,
    free_mods: Checkbox,
    team_type: Dropdown,
    scoring: Dropdown,
    /// the tag combo colour picker and whether it shows (a tag mode; since)
    colour: Dropdown,
    colour_on: (bool, f64),
    name: TextBox,
    name_reset: bool,
    scroll: Scroll,
    drag: Drag,
    hov: [(bool, f64); SLOTS],
    lock_hov: [(bool, f64); SLOTS],
    press: Option<(u8, usize)>,
    shows: Vec<ModShow>,
    panel: Option<Panel>,
    panel_hov: (bool, f64),
    tree: TreeTex,
    /// the mouse is over the panel (its tooltip shows for anyone)
    panel_over: bool,
    /// a missing thumbnail to download: (set id, file)
    pub thumb_request: Option<(i32, std::path::PathBuf)>,
    /// cfg `SongSelectThumbnails`
    pub thumbs: bool,
    header2: String,
    players: String,
    start_label: String,
    all_ready: bool,
    is_host: bool,
    forms: Forms,
    /// the pause button's sprite, hover (on, since) and last click; the hovered thing with a tooltip (0 lock, 1 status, 2 row, 3 pause)
    user: crate::menu::UserPanel,
    pause: Option<Sp>,
    pause_hov: (bool, f64),
    pause_click: f64,
    tip: Option<(u8, usize)>,
    prev_buttons: i32,
    prev_t: f64,
    vw: f32,
}

impl MatchSetup {
    pub fn new(skin: &SkinLookup, res: &[&Resources], l: impl Fn(&str) -> String) -> Self {
        let builtin = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let keys = [
            "MatchSetup_Header",
            "MatchSetup_YouAreAPlayer",
            "MatchSetup_YouAreTheHost",
            "MatchSetup_Ready",
            "MatchSetup_LeaveMatch",
            "MatchSetup_GameName",
            "MatchSetup_ChangePassword",
            "MatchSetup_Beatmap",
            "MatchSetup_ChangeBeatmap",
            "MatchSetup_Mods",
            "MatchSetup_FreeMods",
            "MatchSetup_CurrentPlayers",
            "MatchSetup_SlotOpen",
            "MatchSetup_Locked",
            "MatchSetup_NoMap",
            "MatchSetup_Playing",
            "MatchSetup_StartGame",
            "MatchSetup_ForceStartGame",
            "MatchSetup_NotReady",
            "MatchSetup_TeamMode",
            "MatchSetup_WinCondition",
            "MatchSetup_HostIsChangingTheMap",
            "MatchSetup_PleaseWait",
            "MatchSetup_UpdateToLatest",
            "MatchSetup_DownloadThisMap",
            "MatchSetup_YouDontHaveThisMap",
            "MatchSetup_Pause",
            "MatchSetup_ChangeTeam",
            "MatchSetup_MoveToThisSlot",
            "MatchSetup_LockThisSlot",
            "MatchSetup_UnlockThisSlot",
            "MatchSetup_KickAndLock",
            "MatchSetup_Player_Tooltip",
            "MatchSetup_BeatmapInfo",
            "MatchSetup_NeverPlayed",
            "MatchSetup_ComboColour",
            "MatchSetup_ComboColour_Tooltip",
            "General_Default",
        ];
        let l: HashMap<&'static str, String> = keys.into_iter().map(|k| (k, l(k))).collect();
        let icons = ["lobby-lock", "lobby-unlock", "lobby-boot", "lobby-crown"]
            .into_iter()
            .filter_map(|n| builtin(n).map(|s| (n, s)))
            .collect();
        let small = |k: &str| Button::new(l[k].clone(), YELLOW_GREEN, 0.0, 0.0, 80.0, 18.0);
        let dropdown = |opts: &[&str]| {
            let mut d = Dropdown::new((0.0, 0.0), 90.0);
            d.opts = opts
                .iter()
                .enumerate()
                .map(|(i, s)| (s.to_string(), i as i32))
                .collect();
            d.select(0);
            d
        };
        // the combo colour picker: Default, then orange-red, blue-violet, yellow-green, yellow and light pink (its row peach-puff), each
        // row 10 % darker than its colour
        let mut colour = Dropdown::new((0.0, 260.0), 60.0);
        colour.reverse = true;
        colour.opts = (0..TAG_COLOURS.len() as i32 + 1)
            .map(|i| {
                (
                    if i == 0 {
                        l["General_Default"].clone()
                    } else {
                        " ".into()
                    },
                    i,
                )
            })
            .collect();
        colour.tags = std::iter::once(Some([255, 255, 255, 0]))
            .chain(
                TAG_COLOURS
                    .iter()
                    .map(|c| Some([c.0[0], c.0[1], c.0[2], 255])),
            )
            .collect();
        colour.colours = std::iter::once(Some([0, 0, 0, 240]))
            .chain(
                TAG_COLOURS
                    .iter()
                    .map(|c| Some(crate::widgets::darken([c.1[0], c.1[1], c.1[2], 255], 0.1))),
            )
            .collect();
        colour.select(0);
        let mut name = TextBox::new("", (0.0, 85.0), 320.0, 16.0);
        name.limit = 50;
        Self {
            texts: Texts::new(res),
            caps: button_caps(skin),
            boxes: Checkbox::boxes(skin),
            icons,
            mod_icons: crate::ranking::MODS
                .iter()
                .filter_map(|&(b, n)| builtin(&format!("selection-mod-{n}")).map(|s| (b, s)))
                .collect(),
            start: Button::new(
                l["MatchSetup_Ready"].clone(),
                [99, 139, 228],
                0.0,
                285.0,
                300.0,
                30.0,
            ),
            leave: Button::new(
                l["MatchSetup_LeaveMatch"].clone(),
                [235, 160, 62],
                0.0,
                285.0,
                300.0,
                30.0,
            ),
            password: small("MatchSetup_ChangePassword"),
            beatmap: small("MatchSetup_ChangeBeatmap"),
            mods: small("MatchSetup_ChangeBeatmap"),
            free_mods: Checkbox::new((0.0, 196.0), l["MatchSetup_FreeMods"].clone(), false),
            team_type: dropdown(&TEAM_TYPES),
            scoring: dropdown(&SCORINGS),
            colour,
            colour_on: (false, f64::MIN),
            name,
            name_reset: true,
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: (SLOTS as f32 * 25.0 - 200.0).max(0.0),
            },
            drag: Drag::default(),
            hov: [(false, f64::MIN); SLOTS],
            lock_hov: [(false, f64::MIN); SLOTS],
            press: None,
            shows: (0..=SLOTS)
                .map(|_| ModShow {
                    mods: 0,
                    at: f64::MIN,
                    gone: None,
                })
                .collect(),
            panel: None,
            panel_hov: (false, f64::MIN),
            tree: TreeTex::new(skin),
            panel_over: false,
            thumb_request: None,
            thumbs: true,
            header2: l["MatchSetup_YouAreAPlayer"].clone(),
            players: String::new(),
            start_label: l["MatchSetup_Ready"].clone(),
            all_ready: false,
            is_host: false,
            l,
            forms: Forms::new(skin, res),
            user: crate::menu::UserPanel::new(skin, res, (0.0, 1.0)),
            pause: builtin("editor-button-pause"),
            pause_hov: (false, f64::MIN),
            pause_click: f64::MIN,
            tip: None,
            prev_buttons: 0,
            prev_t: 0.0,
            vw: 640.0,
        }
    }

    /// The tag combo colour as last picked (`TagComboColour`).
    pub fn set_tag_colour(&mut self, c: Option<[u8; 3]>) {
        let v = c
            .and_then(|c| TAG_COLOURS.iter().position(|t| t.0 == c))
            .map_or(0, |i| i as i32 + 1);
        self.colour.select(v);
    }

    pub fn reskin(&mut self, skin: &SkinLookup, res: &[&Resources]) {
        self.caps = button_caps(skin);
        self.user = crate::menu::UserPanel::new(skin, res, self.user.pos);
        self.tree = TreeTex::new(skin)
    }

    /// The name box has the keyboard.
    pub fn typing(&self) -> bool {
        self.name.focused || self.forms.is_open()
    }

    /// `ChangePasswordDialog` with the match's password (less its `//private`).
    pub fn change_password(&mut self, now: f64, old: &str) {
        self.forms
            .change_password(now, &old.replace("//private", ""))
    }

    /// stable's `UpdatePending` pass over a changed match: the texts, the Ready / Start / Not Ready label (with its sounds), the host's
    /// controls, the mods. Returns the sounds.
    pub fn refresh(&mut self, now: f64, m: &Match, me: i32, is_host: bool) -> Vec<&'static str> {
        let mut sounds = vec![];
        self.players = format!(
            "{} ({}/{})",
            self.l["MatchSetup_CurrentPlayers"],
            m.used(),
            m.open()
        );
        if !self.name.focused {
            self.name.text = m.name.clone()
        }
        self.team_type.select(m.team_type as i32);
        self.scoring.select(m.scoring as i32);
        self.free_mods
            .set(m.special & crate::multi::FREE_MOD != 0, now);
        let all_ready = m.ready() == m.used();
        if all_ready != self.all_ready {
            self.all_ready = all_ready;
            if all_ready {
                sounds.push("match-confirm")
            }
        }
        let own = m.slot_of(me).map_or(slot::OPEN, |k| m.status[k]);
        if own == slot::READY && is_host && m.ready() > 1 && m.valid_teams() {
            self.start_label = if all_ready {
                self.l["MatchSetup_StartGame"].clone()
            } else {
                format!(
                    "{} ({}/{})",
                    self.l["MatchSetup_ForceStartGame"],
                    m.ready(),
                    m.used()
                )
            };
        } else if own == slot::NOT_READY {
            if self.start_label != self.l["MatchSetup_Ready"] {
                self.start_label = self.l["MatchSetup_Ready"].clone();
                sounds.push("match-notready")
            }
        } else if self.start_label != self.l["MatchSetup_NotReady"] {
            self.start_label = self.l["MatchSetup_NotReady"].clone();
            sounds.push("match-ready")
        }
        self.start.label = self.start_label.clone();
        if is_host != self.is_host || self.header2.is_empty() {
            self.is_host = is_host;
            self.header2 = self.l[if is_host {
                "MatchSetup_YouAreTheHost"
            } else {
                "MatchSetup_YouAreAPlayer"
            }]
            .clone();
        }
        self.team_type.enabled = is_host;
        self.scoring.enabled = is_host && m.team_type != crate::multi::team_type::TAG_COOP;
        // the combo colour picker shows in the tag modes (fading in over 50 ms; out at once for its label, 50 ms for the box)
        let tag = matches!(
            m.team_type,
            crate::multi::team_type::TAG_COOP | crate::multi::team_type::TAG_TEAM_VS
        );
        if tag != self.colour_on.0 {
            self.colour_on = (tag, now)
        }
        self.free_mods.enabled = is_host;
        // the mods (`UpdateMods`): the match's, then each slot's free ones
        for (k, mods) in std::iter::once(m.mods as i32)
            .chain(
                m.slot_mods
                    .iter()
                    .map(|&s| s as i32 & crate::multi::FREE_MOD_ALLOWED),
            )
            .enumerate()
        {
            let s = &mut self.shows[k];
            if s.mods != mods || s.at == f64::MIN {
                s.gone = (s.at != f64::MIN).then_some((s.mods, now));
                (s.mods, s.at) = (mods, now)
            }
        }
        sounds
    }

    /// `UpdateSong`: the map's panel. Changing: dark grey, no hover. Missing: OrangeRed, the artist line bold, hovering (when it can be
    /// downloaded) fades from the item's own colour (orange: stable's hover starts from it, so the panel stays orange once hovered) to
    /// YellowGreen over 100 ms. Here: orange (pink if never played), its extras, hovering → orange (255, 165, 0). `mode`: the match's.
    pub fn song(&mut self, now: f64, what: SongPanel, mode: u8, unicode: bool) {
        let unselected = |played: bool| if played { ORANGE } else { PINK };
        let l = |k: &str| self.l[k].clone();
        let blank = |title: String,
                     reason: String,
                     colour: [u8; 4],
                     hover: Option<[u8; 3]>,
                     clickable: bool| Panel {
            title,
            artist: format!(" // {reason}"),
            version: String::new(),
            artist_bold: false,
            map: None,
            mode: mode as usize & 3,
            colour,
            unselected: ORANGE,
            hover,
            touched: false,
            at: now,
            clickable,
            thumb: None,
            thumb_t: [f64::NAN; 2],
            thumb_asked: false,
        };
        self.panel = Some(match what {
            SongPanel::Changing => blank(
                l("MatchSetup_HostIsChangingTheMap"),
                l("MatchSetup_PleaseWait"),
                [169, 169, 169, 255],
                None,
                false,
            ),
            SongPanel::Missing {
                name,
                known,
                has_id,
            } => Panel {
                artist_bold: true,
                ..blank(
                    name.to_string(),
                    l(if known {
                        "MatchSetup_UpdateToLatest"
                    } else if has_id {
                        "MatchSetup_DownloadThisMap"
                    } else {
                        "MatchSetup_YouDontHaveThisMap"
                    }),
                    [ORANGE_RED[0], ORANGE_RED[1], ORANGE_RED[2], 255],
                    has_id.then_some(YELLOW_GREEN),
                    has_id,
                )
            },
            SongPanel::Found(d) => {
                // mania (a mania map, or an osu! map in a mania match) adds the key count, "↓" for OD 4 and below
                let version = if d.mode == 3 || d.mode == 0 && mode == 3 {
                    format!(
                        "{} ({}K{})",
                        d.version,
                        d.mania_keys_with(0),
                        if d.od.round_ties_even() <= 4.0 {
                            "↓"
                        } else {
                            ""
                        }
                    )
                } else {
                    d.version.clone()
                };
                Panel {
                    title: d.title_auto(unicode).to_string(),
                    artist: format!("{} // {}", d.artist_auto(unicode), d.creator),
                    version,
                    artist_bold: false,
                    map: Some(d.clone()),
                    mode: if d.mode != 0 {
                        d.mode as usize & 3
                    } else {
                        mode as usize & 3
                    },
                    colour: unselected(d.played),
                    unselected: unselected(d.played),
                    hover: Some([255, 165, 0]),
                    touched: false,
                    at: now,
                    clickable: true,
                    thumb: None,
                    thumb_t: [f64::NAN; 2],
                    thumb_asked: false,
                }
            }
        });
        self.panel_hov = (false, f64::MIN);
    }

    /// Whether the match's map is here (the panel shows it).
    fn has_song(&self) -> bool {
        self.panel.as_ref().is_some_and(|p| p.map.is_some())
    }

    /// The panel's tooltip (`UpdateBeatmapTooltip`): BPM, length and last play (with `mods`' speed), then the map's info line.
    fn panel_tooltip(&self, mods: i32) -> Option<String> {
        let d = self.panel.as_ref()?.map.as_ref()?;
        let rate = osm_beatmap::score::rate(mods);
        let len = d.length_ms / rate;
        // (DateTime ticks: last played after 2000-01-01, as a short date)
        let played = (d.last_played > 630_822_816_000_000_000)
            .then(|| {
                let days = (d.last_played / 10_000_000 - 62_135_596_800).div_euclid(86_400);
                let (y, m, dd) = civil(days);
                format!("{m}/{dd}/{y}")
            })
            .unwrap_or_else(|| "Never".into());
        let info = self
            .l
            .get("MatchSetup_BeatmapInfo")
            .cloned()
            .unwrap_or_default()
            .replace("\\n", "\n")
            .replace("{0}", &crate::select::bpm_text(d, rate))
            .replace("{1:00}", &format!("{:02}", (len / 60000.0) as i64))
            .replace(
                "{2:00}",
                &format!("{:02}", ((len % 60000.0) / 1000.0) as i64),
            )
            .replace("{3}", &played);
        Some(format!("{info}\n{}", crate::select::info_text(d, mods)))
    }

    /// One frame: the sounds to play and what to do.
    pub fn update(
        &mut self,
        now: f64,
        i: &In,
        (w, h): (usize, usize),
        m: &Match,
        me: i32,
    ) -> (Vec<&'static str>, Act) {
        let r = h as f32 / 480.0;
        self.vw = w as f32 / r;
        let vw = crate::width_scaled(self.vw);
        let k = vw / 640.0;
        let mp = (i.mouse.0 / r, i.mouse.1 / r);
        let (press, release) = (
            i.buttons & 1 != 0 && self.prev_buttons & 1 == 0 && !i.taken && !i.leaving,
            i.buttons & 1 == 0 && self.prev_buttons & 1 != 0,
        );
        self.prev_buttons = i.buttons;
        let dt = (now - self.prev_t) as f32;
        self.prev_t = now;
        let free = !i.taken && !i.leaving;
        let mut sounds = vec![];
        let mut act = Act::None;
        self.forms.vw = self.vw;
        self.tip = None;
        if self.forms.is_open() {
            let a = self.forms.update(now, i, mp, press, release, &mut sounds);
            return (
                sounds,
                if let crate::lobby::Act::NewPassword(p) = a {
                    Act::NewPassword(p)
                } else {
                    Act::None
                },
            );
        }
        // places follow the width
        self.start.rect = [vw / 2.0 + 10.0 * k, 285.0, 300.0 * k, 30.0];
        self.leave.rect = [vw / 2.0 - 310.0 * k, 285.0, 300.0 * k, 30.0];
        self.password.rect[0..2].copy_from_slice(&[vw - 226.0, 62.0]);
        self.beatmap.rect[0..2].copy_from_slice(&[vw - 256.0, 112.0]);
        self.mods.rect[0..2].copy_from_slice(&[vw - 288.0, 196.0]);
        self.free_mods.pos = (vw - 200.0, 196.0);
        self.team_type.pos = (vw - 110.0, 220.0);
        self.scoring.pos = (vw - 110.0, 240.0);
        self.colour.pos = (vw - 110.0, 260.0);
        self.name.pos.0 = vw - 330.0;
        // the pause button: TopRight (80, 12), Centre, its texture's size; a click (on press) scales it 1.1 → 1.2, hovering 1 → 1.2
        let pause_on = free
            && self.pause.as_ref().is_some_and(|sp| {
                let (hw, hh) = (
                    sp.img.w as f32 * 0.625 / sp.scale as f32 / 2.0,
                    sp.img.h as f32 * 0.625 / sp.scale as f32 / 2.0,
                );
                (mp.0 - (vw - 80.0)).abs() <= hw && (mp.1 - 12.0).abs() <= hh
            });
        if pause_on != self.pause_hov.0 {
            self.pause_hov = (pause_on, now)
        }
        if pause_on {
            self.tip = Some((3, 0))
        }
        if pause_on && press {
            self.pause_click = now;
            return (sounds, Act::Pause);
        }
        // the user panel at (W/2 − 100, 1)
        self.user.pos.0 = vw / 2.0 - 100.0;
        if self.user.update(
            now,
            if free { mp } else { (-1e6, -1e6) },
            press,
            &mut sounds,
        ) && press
        {
            return (sounds, Act::User);
        }
        // the dropdowns take the click first (an open list lies over the rest)
        for (d, tt) in [(&mut self.team_type, true), (&mut self.scoring, false)] {
            if !d.enabled {
                continue;
            }
            let (pick, took) = d.update(now, mp, press && free, &mut sounds);
            if let Some(v) = pick {
                act = if tt {
                    Act::TeamType(v as u8)
                } else {
                    Act::Scoring(v as u8)
                }
            }
            if took {
                return (sounds, act);
            }
        }
        if self.colour_on.0 {
            let (pick, took) = self.colour.update(
                now,
                if free { mp } else { (-1e6, -1e6) },
                press && free,
                &mut sounds,
            );
            if let Some(v) = pick {
                act = Act::TagColour(v.checked_sub(1).map(|i| TAG_COLOURS[i as usize].0))
            }
            if self.colour.head_hovered() {
                self.tip = Some((4, 0))
            }
            if took {
                return (sounds, act);
            }
        }
        if self.has_song()
            && self
                .start
                .update(now, mp, press, release, free, &mut sounds)
        {
            act = Act::Ready
        }
        if self
            .leave
            .update(now, mp, press, release, free, &mut sounds)
        {
            act = Act::Leave
        }
        let free_mods_on = m.special & crate::multi::FREE_MOD != 0;
        if self.is_host {
            if self
                .password
                .update(now, mp, press, release, free, &mut sounds)
            {
                act = Act::ChangePassword
            }
            if self
                .beatmap
                .update(now, mp, press, release, free, &mut sounds)
            {
                act = Act::ChangeBeatmap
            }
            if release && free && self.free_mods.hit(mp, 80.0) {
                act = Act::FreeMods(!self.free_mods.on);
                sounds.push(if self.free_mods.on {
                    "check-off"
                } else {
                    "check-on"
                })
            }
        }
        if (self.is_host || free_mods_on)
            && self.mods.update(now, mp, press, release, free, &mut sounds)
        {
            act = Act::ChangeMods
        }
        // the map panel: the host's opens song select, a missing map downloads
        // (the panel's background sprite: `menu-button-background` CentreLeft at its sliding x, y 165)
        let px = vw - 340.0
            + 300.0
                * (1.0
                    - ease_out(
                        self.panel
                            .as_ref()
                            .map_or(1.0, |p| ((now - p.at) / 500.0).clamp(0.0, 1.0) as f32),
                    ));
        let (bw, bh) = self.tree.bg.as_ref().map_or((340.0, 46.0), |b| {
            (
                b.img.w as f32 / b.scale as f32 * 0.625,
                b.img.h as f32 / b.scale as f32 * 0.625,
            )
        });
        self.panel_over = free
            && self.panel.is_some()
            && mp.0 >= px
            && mp.0 < px + bw
            && (mp.1 - 165.0).abs() < bh / 2.0;
        let panel_on = self.panel_over
            && self
                .panel
                .as_ref()
                .is_some_and(|p| p.clickable && (self.is_host || p.map.is_none()));
        if panel_on != self.panel_hov.0 {
            self.panel_hov = (panel_on, now);
            if panel_on {
                sounds.push("click-short");
                if let Some(p) = &mut self.panel {
                    p.touched |= p.hover.is_some()
                }
            }
        }
        if release && panel_on {
            act = if self.has_song() {
                Act::ChangeBeatmap
            } else {
                Act::Download
            }
        }
        // the game name: the host's to edit; Enter (or a click elsewhere) commits it
        if press && free {
            let on = self.is_host && self.name.hit(mp);
            if self.name.focused && !on {
                self.name.focused = false;
                act = Act::Name(self.name.text.clone())
            }
            if on && !self.name.focused {
                self.name.focused = true;
                self.name_reset = m.name.contains("(room #")
            }
        }
        if self.name.focused {
            if self.name_reset && i.edits.iter().any(|e: &Edit| !e.text.is_empty()) {
                self.name.text.clear();
                self.name_reset = false
            }
            self.name.typed(i.edits);
            if i.enter {
                self.name.focused = false;
                act = Act::Name(self.name.text.clone())
            }
            if i.escape {
                self.name.focused = false;
                self.name.text = m.name.clone()
            }
        } else if i.escape && !i.leaving {
            act = Act::EscapeOnce
        }
        // the slots: lock (Centre (21k, 10), its texture's size), status block, row; clicks on release over what was pressed
        let area = [2.0, 85.0, 2.0 + 285.0 * k, 285.0];
        let in_area =
            free && mp.0 >= area[0] && mp.0 < area[2] && mp.1 >= area[1] && mp.1 < area[3];
        let mut hit: Option<(u8, usize)> = None;
        for s in 0..SLOTS {
            let y = 85.0 + s as f32 * 25.0 - self.scroll.pos;
            let lock = in_area
                && self.is_host
                && (mp.0 - (2.0 + 21.0 * k)).abs() <= 8.0
                && (mp.1 - (y + 10.0)).abs() <= 8.0;
            let status = in_area
                && mp.0 >= 2.0 + 33.0 * k
                && mp.0 < 2.0 + 33.0 * k + 5.0
                && mp.1 >= y
                && mp.1 < y + 20.0;
            let row = in_area
                && mp.0 >= 2.0 + 41.0 * k
                && mp.0 < 2.0 + (41.0 + 230.0) * k
                && mp.1 >= y
                && mp.1 < y + 20.0;
            // (the lock icon's tooltip shows to everyone; only the host's clicks count)
            let lock_any = in_area
                && (mp.0 - (2.0 + 21.0 * k)).abs() <= 8.0
                && (mp.1 - (y + 10.0)).abs() <= 8.0;
            if lock_any {
                self.tip = Some((0, s))
            } else if status
                && m.team_mode()
                && m.user[s] == me
                && m.status[s] != slot::OPEN
                && m.status[s] != slot::LOCKED
            {
                self.tip = Some((1, s))
            } else if row {
                self.tip = Some((2, s))
            }
            if lock {
                hit = Some((0, s))
            } else if status && m.team_mode() && m.user[s] == me {
                hit = Some((1, s))
            } else if row {
                hit = Some((2, s))
            }
            if row != self.hov[s].0 {
                self.hov[s] = (row, now)
            }
            if lock != self.lock_hov[s].0 {
                self.lock_hov[s] = (lock, now)
            }
        }
        if press {
            self.press = hit
        }
        if release {
            if let (Some(p), true) = (self.press.take(), self.drag.grab.is_none()) {
                if Some(p) == hit {
                    act = match p.0 {
                        0 => Act::Lock(p.1),
                        1 => Act::Team,
                        _ => Act::Slot(p.1),
                    }
                }
            }
        }
        self.drag.update(
            &mut self.scroll,
            i.buttons,
            if press { 1 } else { 0 },
            mp,
            press && in_area,
            i.taken,
            area,
            None,
            dt,
        );
        if in_area && i.wheel != 0.0 {
            let t = self.scroll.target();
            self.scroll
                .go((t - i.wheel * 100.0 * 0.5).clamp(0.0, self.scroll.max), 0.0)
        }
        if self.drag.grab.is_none() {
            self.scroll.step(dt)
        }
        (sounds, act)
    }

    /// The hovered thing's tooltip (the slots' as `UpdatePending` sets them; a player's lock says "You are the host!" on your own slot
    /// whoever the host is, as stable's does).
    pub fn tooltip(
        &self,
        m: &Match,
        me: i32,
        user: &dyn Fn(i32) -> Option<UserInfo>,
    ) -> Option<String> {
        // the map's panel: its facts with the mods in play (the match's and the own free ones)
        if self.panel_over {
            let own = m.slot_of(me).map_or(0, |i| m.slot_mods[i] as i32);
            return self.panel_tooltip(m.mods as i32 | own);
        }
        let (what, s) = self.tip?;
        let player = m.status[s] & slot::HAS_PLAYER != 0;
        let l = |k: &str| self.l[k].clone();
        Some(match what {
            3 => l("MatchSetup_Pause"),
            4 => l("MatchSetup_ComboColour_Tooltip"),
            1 => l("MatchSetup_ChangeTeam"),
            0 => match m.status[s] {
                slot::OPEN => l("MatchSetup_LockThisSlot"),
                slot::LOCKED => l("MatchSetup_UnlockThisSlot"),
                _ if m.user[s] == me => l("MatchSetup_YouAreTheHost"),
                _ => l("MatchSetup_KickAndLock"),
            },
            _ if player => {
                let u = user(m.user[s])?;
                l("MatchSetup_Player_Tooltip")
                    .replace("{0:0}", &(u.level as i32).to_string())
                    .replace("{1:0.00}", &format!("{:.2}", u.accuracy))
                    .replace("{2}", &u.location)
            }
            _ => l("MatchSetup_MoveToThisSlot"),
        })
        .filter(|t| !t.is_empty())
    }

    /// The map's panel (`BeatmapTreeItem` at depth 0.6): see `Panel`.
    fn draw_panel(&mut self, cv: &mut Canvas, now: f64, vw: f32, h: f32) {
        let r = h / 480.0;
        let Some(p) = self.panel.as_mut() else { return };
        let x =
            vw - 340.0 + 300.0 * (1.0 - ease_out(((now - p.at) / 500.0).clamp(0.0, 1.0) as f32));
        let y = 165.0;
        let fade = ((now - p.at) / 200.0).clamp(0.0, 1.0) as f32;
        let extras_a = ((now - p.at) / 300.0).clamp(0.0, 1.0) as f32;
        let (on, at) = self.panel_hov;
        let c = match (p.touched, p.hover) {
            (true, Some(hc)) => {
                let k = ((now - at) / 100.0).clamp(0.0, 1.0) as f32;
                let k = if on { k } else { 1.0 - k };
                let to = [hc[0], hc[1], hc[2], 255];
                std::array::from_fn::<f32, 4, _>(|j| {
                    p.unselected[j] as f32 + (to[j] as f32 - p.unselected[j] as f32) * k
                })
            }
            _ => p.colour.map(f32::from),
        };
        if let Some(bg) = &self.tree.bg {
            crate::select::put(
                cv,
                bg,
                x,
                y,
                (0.0, 0.5),
                1.0,
                [c[0], c[1], c[2]],
                c[3] / 255.0 * fade,
                r,
            )
        }
        let extras = p.map.is_some();
        // the thumbnail (a map with a set id, thumbnails on): drawn 500 ms before it loads (missing: downloaded first), then fading in over
        // 400 ms, additive and dark grey (50) as an unexpanded panel's
        let thumb = p
            .map
            .as_ref()
            .and_then(|d| d.thumb.clone().filter(|_| self.thumbs && d.ids[1] > 0));
        if let (Some(file), true) = (&thumb, p.thumb.is_none()) {
            if p.thumb_t[0].is_nan() {
                p.thumb_t[0] = now
            }
            if now - p.thumb_t[0] >= 500.0 {
                if file.exists() {
                    p.thumb = crate::select::decode_file(file);
                    p.thumb_t[1] = now
                } else if !std::mem::replace(&mut p.thumb_asked, true) {
                    self.thumb_request = p.map.as_ref().map(|d| (d.ids[1], file.clone()))
                }
            }
        }
        if let Some(img) = &p.thumb {
            let sz = 0.625 * 1.425 * 0.5;
            let (tw, th) = (img.w as f32 * sz * r, img.h as f32 * sz * r);
            let a = ((now - p.thumb_t[1]) / 400.0).clamp(0.0, 1.0) as f32 * fade;
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: (x + 5.2) * r + tw / 2.0,
                cy: (y + 0.25) * r,
                w: tw,
                h: th,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [50.0 / 255.0; 3],
                alpha: a,
                additive: true,
            });
        }
        let num2 = if thumb.is_some() { 75.0 } else { 5.0 };
        // the icons push the texts right once the extras show (the mode icon is always there)
        let shift = 5.0 + if extras { 20.0 } else { 3.0 };
        let tc = self.tree.text;
        let tc8 = tc.map(|v| v as u8);
        if extras {
            if let Some(sp) = &self.tree.modes[p.mode] {
                crate::select::put(
                    cv,
                    sp,
                    x + 5.0 + num2 + 1.0,
                    y - 13.0,
                    (0.0, 0.5),
                    0.8,
                    tc,
                    extras_a,
                    r,
                )
            }
            if let Some(sp) = p.map.as_ref().and_then(|d| self.tree.ranks.get(&d.grade)) {
                crate::select::put(
                    cv,
                    sp,
                    x + 5.0 + num2 - 1.0,
                    y + 14.0,
                    (0.0, 0.5),
                    1.0,
                    [255.0; 3],
                    extras_a,
                    r,
                )
            }
        }
        for (s, size, style, dx, dy, a) in [
            (&p.title, 16.0, 0, 0.0, -16.0, fade),
            (&p.artist, 12.0, p.artist_bold as u8, 1.0, -4.0, fade),
            (
                &p.version,
                12.0,
                1,
                1.0,
                7.0,
                if extras { extras_a } else { 0.0 },
            ),
        ] {
            if s.is_empty() || a <= 0.0 {
                continue;
            }
            if let Some(img) = self.texts.img(s, size, style, false, h) {
                put(
                    cv,
                    &img,
                    (x + num2 + shift + dx, y + dy),
                    (0.0, 0.5),
                    tc8,
                    a,
                )
            }
        }
        if let (true, Some(star), Some(d)) = (extras, &self.tree.star, &p.map) {
            crate::select::draw_stars(
                cv,
                star,
                x + shift + num2,
                y + 18.0,
                d.stars.unwrap_or(0.0),
                now - p.at,
                tc,
                1.0,
                r,
            );
        }
    }

    fn mods_at(&self, cv: &mut Canvas, k: usize, (x, y): (f32, f32), scale: f32, now: f64) {
        let r = cv.h as f32 / 480.0;
        let s = &self.shows[k];
        let draw = |cv: &mut Canvas, mods: i32, t0: f64, out: Option<f64>| {
            let names = crate::ranking::mod_slots(mods);
            let mut n = 0;
            for &(bit, _) in crate::ranking::MODS.iter().filter(|m| names.contains(&m.1)) {
                let Some((_, icon)) = self.mod_icons.iter().find(|i| i.0 == bit) else {
                    n += 1;
                    continue;
                };
                let p = ease_out(((now - t0 - 200.0 * n as f64) / 400.0).clamp(0.0, 1.0) as f32);
                let (mut a, sc, mut dy) = (p, scale * (2.0 - p), 0.0);
                if let Some(o) = out {
                    let q = ((now - o) / 400.0).clamp(0.0, 1.0) as f32;
                    a *= 1.0 - q;
                    dy = 20.0 * q * q
                }
                if a > 0.0 {
                    sprite(
                        cv,
                        icon,
                        (x + 20.0 * scale * n as f32) * r,
                        (y + dy) * r,
                        r,
                        0.625 * sc,
                        0.0,
                        (255, 255, 255),
                        a,
                        false,
                    )
                }
                n += 1;
            }
        };
        if let Some((mods, t)) = s.gone {
            draw(cv, mods, f64::MIN, Some(t))
        }
        draw(cv, s.mods, s.at, None);
    }

    pub fn draw(
        &mut self,
        cv: &mut Canvas,
        now: f64,
        m: &Match,
        me: i32,
        user: &dyn Fn(i32) -> Option<UserInfo>,
    ) {
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let vw = crate::width_scaled(cv.w as f32 / r);
        let k = vw / 640.0;
        cv.rect(0.0, 0.0, vw * r, 52.0 * r, [0.0; 3], 1.0, false);
        if let Some(img) = self
            .texts
            .img(&self.l["MatchSetup_Header"], 30.0, 0, true, h)
        {
            put(cv, &img, (0.0, 0.0), (0.0, 0.0), WHITE, 1.0)
        }
        if let Some(img) = self.texts.img(&self.header2, 16.0, 0, true, h) {
            put(cv, &img, (4.0, 26.0), (0.0, 0.0), WHITE, 1.0)
        }
        if let Some(img) = self.texts.img(&self.players, 18.0, 0, true, h) {
            put(cv, &img, (21.0 * k, 60.0), (0.0, 0.0), WHITE, 1.0)
        }
        // the slots
        cv.cmds.push(Cmd::Clip(Some([
            2.0 * r,
            85.0 * r,
            (2.0 + 285.0 * k) * r,
            285.0 * r,
        ])));
        for s in 0..SLOTS {
            let y = 85.0 + s as f32 * 25.0 - self.scroll.pos;
            if y > 285.0 || y + 25.0 < 85.0 {
                continue;
            }
            let st = m.status[s];
            let (bg, block) = match st {
                slot::OPEN => (WHITE, WHITE),
                slot::LOCKED => ([0; 3], [0; 3]),
                slot::NOT_READY => ([214, 255, 151], WHITE),
                slot::READY => (YELLOW_GREEN, YELLOW_GREEN),
                slot::NO_MAP => (ORANGE_RED, ORANGE_RED),
                slot::PLAYING => (LIGHT_BLUE, LIGHT_BLUE),
                _ => (WHITE, WHITE),
            };
            let block = if m.team_mode() && st != slot::OPEN && st != slot::LOCKED {
                if m.team[s] == crate::multi::Team::Blue {
                    [0, 0, 255]
                } else {
                    [255, 0, 0]
                }
            } else {
                block
            };
            let (on, at) = self.hov[s];
            let p = ((now - at) / 60.0).clamp(0.0, 1.0) as f32;
            let ra = if at == f64::MIN {
                50.0 / 255.0
            } else if on {
                50.0 / 255.0 + (0.4 - 50.0 / 255.0) * p
            } else {
                0.4 + (0.2 - 0.4) * p
            };
            cv.rect(
                (2.0 + 41.0 * k) * r,
                y * r,
                (2.0 + (41.0 + 230.0) * k) * r,
                (y + 20.0) * r,
                bg.map(f32::from),
                ra,
                false,
            );
            cv.rect(
                (2.0 + 33.0 * k) * r,
                y * r,
                (2.0 + 33.0 * k + 5.0) * r,
                (y + 20.0) * r,
                block.map(f32::from),
                1.0,
                false,
            );
            let id = m.user[s];
            let u = (id >= 0 && st & slot::HAS_PLAYER != 0)
                .then(|| user(id))
                .flatten();
            let (name, info) = match (st, &u) {
                (slot::OPEN, _) => (self.l["MatchSetup_SlotOpen"].clone(), String::new()),
                (slot::LOCKED, _) => (self.l["MatchSetup_Locked"].clone(), String::new()),
                (_, Some(u)) => {
                    let suffix = match st {
                        slot::NO_MAP => format!(" {}", self.l["MatchSetup_NoMap"]),
                        slot::PLAYING => format!(" {}", self.l["MatchSetup_Playing"]),
                        _ => String::new(),
                    };
                    (
                        u.name.clone() + &suffix,
                        if st != slot::PLAYING && u.rank > 0 {
                            format!("#{}", u.rank)
                        } else {
                            String::new()
                        },
                    )
                }
                _ => (String::new(), String::new()),
            };
            if let Some(img) = self.texts.img(&name, 18.0, 0, true, h) {
                put(cv, &img, (2.0 + 42.0 * k, y), (0.0, 0.0), WHITE, 1.0)
            }
            if let Some(img) = self.texts.img(&info, 12.0, 0, false, h) {
                put(
                    cv,
                    &img,
                    (2.0 + 194.0 * k + 77.0, y + 3.0),
                    (1.0, 0.0),
                    WHITE,
                    1.0,
                )
            }
            // the icon: lock / unlock for empty slots, the host's crown, a boot for the host to kick with (else unlock), grey for players
            let icon = if st == slot::LOCKED {
                "lobby-lock"
            } else if id >= 0 && id == m.host {
                "lobby-crown"
            } else if st & slot::HAS_PLAYER != 0 && self.is_host {
                "lobby-boot"
            } else {
                "lobby-unlock"
            };
            if let Some(sp) = self.icons.get(icon) {
                let (on, at) = self.lock_hov[s];
                let p = ((now - at) / 100.0).clamp(0.0, 1.0) as f32;
                let ang = 0.1
                    * if at == f64::MIN {
                        0.0
                    } else if on {
                        p
                    } else {
                        1.0 - p
                    };
                let c = if self.is_host { WHITE } else { LIGHT_GRAY };
                sprite(
                    cv,
                    sp,
                    (2.0 + 21.0 * k) * r,
                    (y + 10.0) * r,
                    r,
                    0.625,
                    ang,
                    (c[0], c[1], c[2]),
                    1.0,
                    false,
                );
            }
            self.mods_at(cv, 1 + s, (2.0 + 170.0 * k, y + 10.0), 0.5, now);
            let _ = me;
        }
        cv.cmds.push(Cmd::Clip(None));
        // the right side
        for (key, y) in [
            ("MatchSetup_GameName", 62.0),
            ("MatchSetup_Beatmap", 112.0),
            ("MatchSetup_Mods", 196.0),
        ] {
            if let Some(img) = self.texts.img(&self.l[key], 18.0, 0, true, h) {
                put(cv, &img, (vw - 335.0, y), (0.0, 0.0), WHITE, 1.0)
            }
        }
        self.name.draw(cv, &mut self.texts, now, 1.0);
        if self.is_host {
            for b in [&self.password, &self.beatmap] {
                b.draw(cv, &self.caps, &mut self.texts, now, 1.0)
            }
            self.free_mods.draw(
                cv,
                now,
                (&self.boxes.0, &self.boxes.1),
                &mut self.texts,
                1.0,
            );
        }
        if self.is_host || m.special & crate::multi::FREE_MOD != 0 {
            self.mods.draw(cv, &self.caps, &mut self.texts, now, 1.0)
        }
        self.draw_panel(cv, now, vw, h);
        self.mods_at(cv, 0, (vw - 310.0, 235.0), 1.0, now);
        for (key, y) in [
            ("MatchSetup_TeamMode", 220.0),
            ("MatchSetup_WinCondition", 240.0),
        ] {
            if let Some(img) = self.texts.img(&self.l[key], 12.0, 1, true, h) {
                put(cv, &img, (vw - 115.0, y), (1.0, 0.0), WHITE, 1.0)
            }
        }
        let (on, at) = self.colour_on;
        let fade = ((now - at) / 50.0).clamp(0.0, 1.0) as f32;
        let colour_a = if on {
            fade
        } else if at == f64::MIN {
            0.0
        } else {
            1.0 - fade
        };
        if on {
            if let Some(img) = self
                .texts
                .img(&self.l["MatchSetup_ComboColour"], 12.0, 1, true, h)
            {
                put(cv, &img, (vw - 115.0, 260.0), (1.0, 0.0), WHITE, fade)
            }
        }
        if self.has_song() {
            self.start.draw(cv, &self.caps, &mut self.texts, now, 1.0)
        }
        self.leave.draw(cv, &self.caps, &mut self.texts, now, 1.0);
        // the open dropdown over everything
        let (a, b) = if self.scoring.is_open() {
            (&self.team_type, &self.scoring)
        } else {
            (&self.scoring, &self.team_type)
        };
        if colour_a > 0.0 {
            self.colour.draw(cv, now, &mut self.texts, colour_a)
        }
        a.draw(cv, now, &mut self.texts, 1.0);
        b.draw(cv, now, &mut self.texts, 1.0);
        self.user.draw(cv, now, r);
        // the pause button over the header band
        if let Some(sp) = &self.pause {
            let (on, at) = self.pause_hov;
            let hp = ((now - at) / 100.0).clamp(0.0, 1.0) as f32;
            let hover = if at == f64::MIN {
                1.0
            } else if on {
                1.0 + 0.2 * ease_out(hp)
            } else {
                1.2 - 0.2 * ease_out(hp)
            };
            let cp = (now - self.pause_click) / 100.0;
            let sc = if (0.0..1.0).contains(&cp) {
                1.1 + 0.1 * ease_out(cp as f32)
            } else {
                hover
            };
            sprite(
                cv,
                sp,
                (vw - 80.0) * r,
                12.0 * r,
                r,
                0.625 * sc,
                0.0,
                (255, 255, 255),
                1.0,
                false,
            );
        }
        self.forms.draw(cv, now);
    }
}

/// Days since 1970-01-01 → (year, month, day) (proleptic Gregorian).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}
