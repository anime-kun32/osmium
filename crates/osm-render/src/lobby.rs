//! The multiplayer lobby (stable's `Lobby` mode, its match rows `LobbyMatch` and the Create New Game / password dialogs). Virtual
//! units, 480 high, x from the left (widescreen-aware managers):
//! - "Multiplayer Lobby" 24 pt at (0, 0); "Showing {0} of {1} matches" (first "Loading...") 12 pt at (170, 8).
//! - a black (alpha 180/255) band (0, 40) to (W, 321); play mode tabs (`pTabCollection` at (50, 40), Crimson: All, osu!, osu!taiko,
//!   osu!catch, osu!mania; cfg LobbyPlayMode, −1 All).
//! - pButtons 200 × 25 at y 293: Back to Menu (W/2 − 310, (235,160,62)), New Game (W/2 − 100, (99,139,228)), Quick Join (W/2 + 110,
//!   YellowGreen).
//! - the match list: a scroll area (0, 75) W × 216, rows 49 apart at x 3 (`Row`); "There are no matches available..." (or
//!   "Loading..." until the sign-in finished) 18 pt bold Centre at (W/2, 180) when no row passes the filters.
//! - the filters (Owned Beatmaps, Games with Friends, Show In-Progress, Show Full, Show Locked, Search) are built in a sprite manager
//!   masked to (0, 40, 640, 35) though they sit at y 2..36: stable never shows them (their toggle button isn't added), so they only
//!   filter by their cfg values (LobbyShowExistingOnly, LobbyShowFriendsOnly, LobbyShowInProgress, LobbyShowFull,
//!   LobbyShowPassworded); the search text is always empty.
use crate::dialog::{button_caps, button_tint, draw_button_sized, out_bounce, prog};
use crate::draw::{Canvas, Cmd};
use crate::multi::{slot, Listed, Match, SLOTS};
use crate::options::{Drag, Scroll};
use crate::skinned::{ease_out, sprite, Sp};
use crate::text_edit::{Edit, TextEdit};
use crate::widgets::{put, Checkbox, Dropdown, Texts};
use osm_assets::{Image, Resources, SkinLookup};
use std::{collections::HashMap, sync::Arc};

const WHITE: [u8; 3] = [255; 3];
const GRAY: [u8; 3] = [128; 3];
const CRIMSON: [u8; 3] = [220, 20, 60];
const ORANGE_RED: [u8; 3] = [255, 69, 0];
const YELLOW_GREEN: [u8; 3] = [154, 205, 50];
const LIME_GREEN: [u8; 3] = [50, 205, 50];
const LIGHT_GRAY: [u8; 3] = [211; 3];

/// A user as the lobby and match setup show them (from the online users list).
#[derive(Clone, Default)]
pub struct UserInfo {
    pub name: String,
    pub rank: i32,
    pub level: f32,
    pub accuracy: f32,
    pub friend: bool,
    pub country: u8,
    pub location: String,
    pub avatar: Option<Arc<Image>>,
}

/// The play modes' names (`PlayModes` descriptions).
pub const MODE_NAMES: [&str; 4] = ["osu!", "osu!taiko", "osu!catch", "osu!mania"];
/// `MatchTeamTypes` descriptions.
pub const TEAM_TYPES: [&str; 4] = ["Head-to-head", "Tag co-op", "Team VS", "Tag-team VS"];
/// `MatchScoringTypes` descriptions.
pub const SCORINGS: [&str; 4] = ["Score", "Accuracy", "Combo", "Score v2"];

/// .NET's "#,#": thousands grouped, nothing for 0.
fn hash_grouped(v: f32) -> String {
    let n = v.round() as i64;
    if n == 0 {
        String::new()
    } else {
        crate::bancho::grouped(n)
    }
}

/// The row's rank line: "rank: lowest - highest" (one rank alone; "?" past an unranked player).
pub fn rank_line(ranks: &[i32]) -> String {
    let (mut lo, mut hi, mut unranked) = (1000000f32, 0f32, false);
    for &r in ranks {
        let r = r as f32;
        if r < lo {
            if r == 0.0 {
                unranked = true
            } else {
                lo = r
            }
        }
        if r > hi {
            hi = r
        }
    }
    "rank: ".to_string()
        + &if unranked {
            if hi > 0.0 {
                format!("{} - ?", hash_grouped(lo))
            } else {
                " ?".into()
            }
        } else if lo != hi {
            format!("{} - {}", hash_grouped(lo), hash_grouped(hi))
        } else {
            hash_grouped(lo)
        }
}

/// A linear fade (alpha) from the value at the change.
#[derive(Clone, Copy)]
pub(crate) struct Fade {
    from: f32,
    to: f32,
    t0: f64,
    dur: f64,
}
impl Fade {
    pub(crate) fn new(v: f32) -> Self {
        Self {
            from: v,
            to: v,
            t0: 0.0,
            dur: 0.0,
        }
    }
    pub(crate) fn at(&self, now: f64) -> f32 {
        self.from + (self.to - self.from) * prog(now, self.t0, self.dur.max(1e-9))
    }
    pub(crate) fn go(&mut self, to: f32, dur: f64, now: f64) {
        *self = Fade {
            from: self.at(now),
            to,
            t0: now,
            dur,
        }
    }
    fn from_zero(&mut self, dur: f64, now: f64) {
        *self = Fade {
            from: 0.0,
            to: 1.0,
            t0: now,
            dur,
        }
    }
}

/// One match's row (`LobbyMatch`): its place (moving 500 ms ease out when the list reorders), fade, hover, whether its map was found.
struct Row {
    id: i32,
    y: (f32, f32, f64),
    alpha: Fade,
    hov: (bool, f64),
    found: Option<bool>,
    bg: [u8; 3],
    filtered: bool,
    gone: bool,
    /// per non-host slot: avatar background (colour, alpha)
    slots: [([u8; 3], f32, Fade); SLOTS - 1],
    /// per avatar (the host's first): its user and when their picture came in (NaN until then)
    avatars: [(i32, f64); SLOTS],
}

impl Row {
    fn y(&self, now: f64) -> f32 {
        let (from, to, t) = self.y;
        from + (to - from) * ease_out(prog(now, t, 500.0))
    }
}

/// A pButton: label, colour, place and size; hover (on, since), white flash, press.
pub(crate) struct Button {
    pub(crate) label: String,
    pub(crate) colour: [u8; 3],
    pub(crate) rect: [f32; 4],
    hov: (bool, f64),
    flash: f64,
    pressed: bool,
}

impl Button {
    pub(crate) fn new(label: String, colour: [u8; 3], x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            label,
            colour,
            rect: [x, y, w, h],
            hov: (false, f64::MIN),
            flash: f64::MIN,
            pressed: false,
        }
    }
    fn hit(&self, m: (f32, f32)) -> bool {
        let [x, y, w, h] = self.rect;
        m.0 >= x && m.0 < x + w && m.1 >= y && m.1 < y + h
    }
    /// Hover sound, click (on release over it after a press on it, `click-short-confirm` + flash).
    pub(crate) fn update(
        &mut self,
        now: f64,
        m: (f32, f32),
        press: bool,
        release: bool,
        free: bool,
        sounds: &mut Vec<&'static str>,
    ) -> bool {
        let on = free && self.hit(m);
        if on != self.hov.0 {
            self.hov = (on, now);
            if on {
                sounds.push("click-short")
            }
        }
        if press {
            self.pressed = on
        }
        if release && std::mem::take(&mut self.pressed) && on {
            sounds.push("click-short-confirm");
            self.flash = now;
            return true;
        }
        false
    }
    pub(crate) fn draw(
        &self,
        cv: &mut Canvas,
        caps: &Option<(Sp, Sp, Sp)>,
        texts: &mut Texts,
        now: f64,
        alpha: f32,
    ) {
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let [x, y, w, bh] = self.rect;
        if let Some(c) = caps {
            draw_button_sized(
                cv,
                c,
                x,
                y,
                w,
                bh,
                button_tint(self.colour, self.hov, self.flash, now),
                alpha,
                r,
            )
        }
        if let Some(img) = texts.img(&self.label, 14.0 * bh / 18.0, 3, true, h) {
            put(
                cv,
                &img,
                (x + w / 2.0, y + bh / 2.0),
                (0.5, 0.5),
                WHITE,
                alpha,
            )
        }
    }
}

/// pTextBox: white bold text on (50,50,50,200) with a 2 px border (white focused, (180,180,180) alpha 80 otherwise) and a caret.
pub(crate) struct TextBox {
    pub text: String,
    edit: TextEdit,
    pub pos: (f32, f32),
    pub width: f32,
    pub size: f32,
    pub limit: usize,
    pub focused: bool,
    pub password: bool,
}

impl TextBox {
    pub(crate) fn new(text: &str, pos: (f32, f32), width: f32, size: f32) -> Self {
        Self {
            text: text.into(),
            edit: TextEdit::default(),
            pos,
            width,
            size,
            limit: 50,
            focused: false,
            password: false,
        }
    }
    fn height(&self) -> f32 {
        self.size * 1.5
    }
    pub(crate) fn hit(&self, m: (f32, f32)) -> bool {
        m.0 >= self.pos.0
            && m.0 < self.pos.0 + self.width
            && m.1 >= self.pos.1
            && m.1 < self.pos.1 + self.height()
    }
    pub(crate) fn typed(&mut self, edits: &[Edit]) -> bool {
        if !self.focused || edits.is_empty() {
            return false;
        }
        let before = self.text.clone();
        self.edit.apply(&mut self.text, edits, true, self.limit);
        before != self.text
    }
    pub(crate) fn draw(&self, cv: &mut Canvas, texts: &mut Texts, now: f64, alpha: f32) {
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let (x, y, w, bh) = (self.pos.0, self.pos.1, self.width, self.height());
        let (bc, ba) = if self.focused {
            (WHITE, 1.0)
        } else {
            ([180; 3], 80.0 / 255.0)
        };
        cv.rect(
            x * r,
            y * r,
            (x + w) * r,
            (y + bh) * r,
            [50.0; 3],
            200.0 / 255.0 * alpha,
            false,
        );
        let b = 2.0;
        for [x0, y0, x1, y1] in [
            [x * r, y * r, (x + w) * r, y * r + b],
            [x * r, (y + bh) * r - b, (x + w) * r, (y + bh) * r],
            [x * r, y * r, x * r + b, (y + bh) * r],
            [(x + w) * r - b, y * r, (x + w) * r, (y + bh) * r],
        ] {
            cv.rect(x0, y0, x1, y1, bc.map(f32::from), ba * alpha, false);
        }
        let shown: String = if self.password {
            "*".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        };
        if let Some(img) = texts.img(&shown, self.size, 1, false, h) {
            put(cv, &img, (x + 2.0, y + bh / 2.0), (0.0, 0.5), WHITE, alpha)
        }
        if self.focused {
            let before: String = if self.password {
                "*".repeat(self.edit.before_caret(&self.text).chars().count())
            } else {
                self.edit.before_caret(&self.text).to_string()
            };
            let cx = x + 2.0 + Texts::pad(self.size) + texts.advance(&before, self.size, 1, h);
            let blink = 0.4 + 0.6 * (1.0 - ((now / 1000.0).fract() as f32));
            cv.rect(
                cx * r,
                (y + 3.0) * r,
                (cx + 1.0) * r,
                (y + bh - 3.0) * r,
                [255.0; 3],
                blink * alpha,
                false,
            );
        }
    }
}

/// The lobby's forms: stable's `CreateGameDialog` / `JoinGameDialog` (pDialogs with controls of their own).
pub(crate) enum Form {
    Create {
        name: TextBox,
        name_reset: bool,
        use_password: Checkbox,
        public_history: Checkbox,
        password: TextBox,
        players: Dropdown,
        password_shown: (bool, f64),
    },
    Join {
        info: Match,
        password: TextBox,
    },
    /// match setup's `ChangePasswordDialog`
    Password {
        password: TextBox,
    },
}

/// An open form: it, the time it opened, its two option buttons, closing since.
pub(crate) struct Shown {
    form: Form,
    at: f64,
    buttons: [Button; 2],
    closed: Option<f64>,
}

/// What the lobby asks of the game.
#[derive(Debug, PartialEq)]
pub enum Act {
    None,
    /// Back to Menu / Esc
    Back,
    /// New Game: the create dialog may open (the game checks the connection and the library first, `create_dialog`)
    NewGame,
    QuickJoin,
    /// a row was clicked
    Join(Match),
    /// the create dialog's Start Game: name, password, history public, slots
    Create {
        name: String,
        password: Option<String>,
        public_history: bool,
        slots: usize,
    },
    /// the password dialog's Join Game
    JoinWithPassword(Match, String),
    /// the Change Password dialog closed (OK, Cancel or Esc alike: stable keeps the text either way)
    NewPassword(String),
    /// the play mode tab changed (cfg LobbyPlayMode)
    Mode(i32),
    /// a notification (stable's hard-coded English)
    Notify(String),
}

/// One frame's input: mouse (window px), held buttons, wheel, typing, Esc / Enter; `taken`: an overlay has the mouse.
pub struct In<'a> {
    pub mouse: (f32, f32),
    pub buttons: i32,
    pub wheel: f32,
    pub edits: &'a [Edit],
    pub escape: bool,
    pub enter: bool,
    pub taken: bool,
    pub leaving: bool,
}

/// The lobby's filters (their cfg values).
#[derive(Clone, Copy, Default)]
pub struct Filters {
    pub mode: i32,
    pub existing_only: bool,
    pub friends_only: bool,
    pub in_progress: bool,
    pub full: bool,
    pub locked: bool,
}

pub struct Lobby {
    texts: Texts,
    caps: Option<(Sp, Sp, Sp)>,
    tab: Option<Sp>,
    lock: Option<Sp>,
    avatar_bg: Option<Sp>,
    mode_icons: [Option<Sp>; 4],
    l: HashMap<&'static str, String>,
    rows: Vec<Row>,
    scroll: Scroll,
    drag: Drag,
    content_h: f32,
    buttons: [Button; 3],
    tabs_hov: [(bool, f64); 5],
    tab_press: Option<usize>,
    row_press: Option<i32>,
    pub filters: Filters,
    header2: String,
    no_matches: Fade,
    no_matches_text: String,
    forms: Forms,
    prev_buttons: i32,
    prev_t: f64,
    vw: f32,
}

/// The open pDialog-like form and those fading out, with what they draw with.
pub(crate) struct Forms {
    texts: Texts,
    caps: Option<(Sp, Sp, Sp)>,
    boxes: (Option<Sp>, Option<Sp>),
    form: Option<Shown>,
    fading: Vec<Shown>,
    pub(crate) vw: f32,
}

impl Lobby {
    pub fn new(
        skin: &SkinLookup,
        res: &[&Resources],
        l: impl Fn(&str) -> String,
        filters: Filters,
    ) -> Self {
        let builtin = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let keys = [
            "Lobby_Header",
            "Lobby_NewGame",
            "Lobby_QuickJoin",
            "Lobby_BackToMenu",
            "Lobby_All",
            "Lobby_NoMatch",
            "General_Loading",
            "Lobby_FilteredMatches",
            "LobbyMatch_InProgress",
            "LobbyMatch_ChangingBeatmap",
        ];
        let l: HashMap<&'static str, String> = keys.into_iter().map(|k| (k, l(k))).collect();
        let b = |k: &str, c, x| Button::new(l[k].clone(), c, x, 293.0, 200.0, 25.0);
        Self {
            texts: Texts::new(res),
            caps: button_caps(skin),
            tab: builtin("selection-tab"),
            lock: builtin("lobby-lock"),
            avatar_bg: builtin("lobby-avatar"),
            mode_icons: [
                "mode-osu-small",
                "mode-taiko-small",
                "mode-fruits-small",
                "mode-mania-small",
            ]
            .map(builtin),
            rows: vec![],
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            drag: Drag::default(),
            content_h: 0.0,
            buttons: [
                b("Lobby_BackToMenu", [235, 160, 62], -310.0),
                b("Lobby_NewGame", [99, 139, 228], -100.0),
                b("Lobby_QuickJoin", YELLOW_GREEN, 110.0),
            ],
            tabs_hov: [(false, f64::MIN); 5],
            tab_press: None,
            row_press: None,
            filters,
            header2: l["General_Loading"].clone(),
            no_matches: Fade::new(0.0),
            no_matches_text: l["General_Loading"].clone(),
            l,
            forms: Forms::new(skin, res),
            prev_buttons: 0,
            prev_t: 0.0,
            vw: 640.0,
        }
    }

    pub fn reskin(&mut self, skin: &SkinLookup) {
        self.caps = button_caps(skin);
        self.forms.caps = button_caps(skin)
    }

    /// A dialog of the lobby is open.
    pub fn form_open(&self) -> bool {
        self.forms.is_open()
    }

    /// Lay the list out again (stable's `LobbyUpdatePending` pass): rows passing the filters 49 apart, new ones fading in from zero
    /// over 500 ms, filtered ones out over 300; `ready`: the sign-in finished (else the empty list says "Loading...").
    pub fn relayout(
        &mut self,
        now: f64,
        matches: &[Listed],
        user: &dyn Fn(i32) -> Option<UserInfo>,
        has_map: &dyn Fn(&str) -> bool,
        ready: bool,
    ) {
        let mut sorted: Vec<&Listed> = matches.iter().collect();
        sorted.sort_by_key(|l| l.order);
        self.rows.retain(|r| !r.gone || r.alpha.at(now) > 0.0);
        for r in &mut self.rows {
            if !r.gone && !matches.iter().any(|l| l.m.id == r.id) {
                r.gone = true;
                r.alpha.go(0.0, 50.0, now)
            }
        }
        let (mut y, mut shown) = (0.0, 0);
        for l in sorted {
            let pass = self.check(&l.m, user, has_map);
            let k = match self.rows.iter().position(|r| r.id == l.m.id && !r.gone) {
                Some(k) => k,
                None => {
                    if !pass {
                        continue;
                    }
                    self.rows.push(Row {
                        id: l.m.id,
                        y: (y, y, now),
                        alpha: Fade::new(0.0),
                        hov: (false, f64::MIN),
                        found: None,
                        bg: WHITE,
                        filtered: true,
                        gone: false,
                        slots: std::array::from_fn(|_| (WHITE, 0.0, Fade::new(0.0))),
                        avatars: [(-1, f64::NAN); SLOTS],
                    });
                    self.rows.len() - 1
                }
            };
            let row = &mut self.rows[k];
            if pass {
                shown += 1;
                if row.filtered {
                    row.alpha.from_zero(500.0, now);
                    row.y = (y, y, now)
                } else if row.y.1 != y {
                    row.y = (row.y(now), y, now)
                }
                row.filtered = false;
                Self::refresh_row(row, &l.m, has_map, now);
                y += 49.0;
            } else if !row.filtered {
                row.alpha.go(0.0, 300.0, now);
                row.filtered = true
            }
        }
        self.header2 = self.l["Lobby_FilteredMatches"]
            .replace("{0}", &shown.to_string())
            .replace("{1}", &matches.len().to_string());
        if shown > 0 {
            self.no_matches.go(0.0, 50.0, now)
        } else {
            self.no_matches_text = if ready {
                self.l["Lobby_NoMatch"].replace("\\n", "\n")
            } else {
                self.l["General_Loading"].clone()
            };
            self.no_matches.go(1.0, 50.0, now);
        }
        self.content_h = y + 50.0;
        self.scroll.max = (self.content_h - 216.0).max(0.0);
    }

    /// The row background (purple when you have the map; stable keeps white until a lookup changes the answer) and slot colours.
    fn refresh_row(row: &mut Row, m: &Match, has_map: &dyn Fn(&str) -> bool, now: f64) {
        let found = !m.beatmap_md5.is_empty() && has_map(&m.beatmap_md5);
        if row.found.unwrap_or(false) != found {
            row.bg = if found { [185, 64, 255] } else { [202; 3] }
        }
        row.found = Some(found);
        let mut k = 0;
        for i in 0..SLOTS {
            if m.user[i] == m.host {
                continue;
            }
            if k >= SLOTS - 1 {
                break;
            }
            let (c, a) = match m.status[i] {
                slot::LOCKED => ([0; 3], 100.0 / 255.0 * 100.0 / 255.0),
                slot::OPEN => (YELLOW_GREEN, 100.0 / 255.0),
                _ => (ORANGE_RED, 1.0),
            };
            let s = &mut row.slots[k];
            if s.0 != c || s.1 != a {
                (s.0, s.1) = (c, a);
                s.2.go(a, 200.0, now)
            }
            k += 1;
        }
    }

    /// stable's `CheckFilter` (the search text is never typed: always empty).
    fn check(
        &self,
        m: &Match,
        user: &dyn Fn(i32) -> Option<UserInfo>,
        has_map: &dyn Fn(&str) -> bool,
    ) -> bool {
        let f = self.filters;
        if f.mode >= 0 && m.mode as i32 != f.mode {
            return false;
        }
        if !f.full && m.free() == 0 {
            return false;
        }
        if !f.in_progress && m.in_progress {
            return false;
        }
        if f.friends_only
            && !m
                .user
                .iter()
                .any(|&id| id >= 0 && user(id).is_some_and(|u| u.friend))
        {
            return false;
        }
        if !f.locked && m.password_required() {
            return false;
        }
        if f.existing_only && !has_map(&m.beatmap_md5) {
            return false;
        }
        true
    }

    /// The create dialog (`CreateGameDialog`): game name "<you>'s game" (replaced on the first edit), "Require password to join",
    /// "Make match history publicly viewable" and the password row (shown with the password), Max Players 2-8 or 16 (8).
    pub fn create_dialog(&mut self, now: f64, user: &str) {
        let mut players = Dropdown::new((150.0, 190.0), 200.0);
        players.opts = (2..=8)
            .chain([SLOTS])
            .map(|n| (format!("{n} players"), n as i32))
            .collect();
        players.select(8);
        let mut name = TextBox::new(&format!("{user}'s game"), (150.0, 100.0), 450.0, 16.0);
        name.focused = true;
        let form = Form::Create {
            name,
            name_reset: true,
            use_password: Checkbox::new((30.0, 130.0), "Require password to join".into(), false),
            public_history: Checkbox::new(
                (260.0, 130.0),
                "Make match history publicly viewable".into(),
                true,
            ),
            password: TextBox::new("", (150.0, 160.0), 450.0, 16.0),
            players,
            password_shown: (false, f64::MIN),
        };
        self.forms.open(form, 250.0, "Start Game", now);
    }

    /// The password dialog (`JoinGameDialog`).
    pub fn password_dialog(&mut self, now: f64, info: Match) {
        let mut password = TextBox::new("", (150.0, 120.0), 450.0, 16.0);
        password.focused = true;
        self.forms
            .open(Form::Join { info, password }, 180.0, "Join Game", now);
    }

    /// Close the open dialog (Cancel, or done).
    pub fn close_form(&mut self, now: f64) {
        self.forms.close(now)
    }

    /// One frame: returns the sounds to play and what to do.
    pub fn update(
        &mut self,
        now: f64,
        i: &In,
        (w, h): (usize, usize),
        matches: &[Listed],
    ) -> (Vec<&'static str>, Act) {
        let r = h as f32 / 480.0;
        self.vw = w as f32 / r;
        let vw = crate::width_scaled(self.vw);
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        let (press, release) = (
            i.buttons & 1 != 0 && self.prev_buttons & 1 == 0 && !i.taken && !i.leaving,
            i.buttons & 1 == 0 && self.prev_buttons & 1 != 0,
        );
        self.prev_buttons = i.buttons;
        let dt = (now - self.prev_t) as f32;
        self.prev_t = now;
        let mut sounds = vec![];
        self.forms.vw = self.vw;
        if self.forms.is_open() {
            let a = self.forms.update(now, i, m, press, release, &mut sounds);
            return (sounds, a);
        }
        for (k, b) in self.buttons.iter_mut().enumerate() {
            b.rect[0] = vw / 2.0 + [-310.0, -100.0, 110.0][k]
        }
        let free = !i.taken && !i.leaving;
        let mut act = Act::None;
        for k in 0..3 {
            if self.buttons[k].update(now, m, press, release, free, &mut sounds) {
                act = [Act::Back, Act::NewGame, Act::QuickJoin]
                    .into_iter()
                    .nth(k)
                    .unwrap()
            }
        }
        if i.escape && !i.leaving {
            act = Act::Back
        }
        // tabs: (50 + 74 i, 32) with the tab texture's origin at (70, 12) of 143 × 24 (1×): x − 43.75 .. + 45.6, y − 7.5 .. + 7.5
        for k in 0..5 {
            let (tx, ty) = (50.0 + 74.0 * k as f32, 32.0);
            let on = free
                && m.0 >= tx - 43.75
                && m.0 < tx + 45.6
                && m.1 >= ty - 7.5
                && m.1 < ty + 7.5
                && self.filters.mode != k as i32 - 1;
            if on != self.tabs_hov[k].0 {
                self.tabs_hov[k] = (on, now);
                if on {
                    sounds.push("click-short")
                }
            }
            if press && on {
                self.tab_press = Some(k)
            }
            if release && on && self.tab_press == Some(k) {
                sounds.push("click-short-confirm");
                self.filters.mode = k as i32 - 1;
                act = Act::Mode(self.filters.mode);
            }
        }
        if release {
            self.tab_press = None
        }
        // the list: hover / click (on release) a row; drag / wheel scroll it
        let area = [0.0, 75.0, vw, 291.0];
        let in_area = m.0 >= area[0] && m.0 < area[2] && m.1 >= area[1] && m.1 < area[3];
        let hovered = if free && in_area {
            self.rows
                .iter()
                .find(|r| {
                    !r.filtered && !r.gone && {
                        let y = 75.0 + r.y(now) - self.scroll.pos;
                        m.0 >= 3.0 && m.0 < vw - 12.0 && m.1 >= y && m.1 < y + 48.0
                    }
                })
                .map(|r| r.id)
        } else {
            None
        };
        for row in &mut self.rows {
            let on = hovered == Some(row.id);
            if on != row.hov.0 {
                row.hov = (on, now);
                if on {
                    sounds.push("click-short")
                }
            }
        }
        if press {
            self.row_press = hovered
        }
        if release {
            if let (Some(id), true) = (self.row_press.take(), hovered.is_some()) {
                if hovered == Some(id) && !self.drag.grab.as_ref().is_some() {
                    if let Some(l) = matches.iter().find(|l| l.m.id == id) {
                        sounds.push("click-short-confirm");
                        act = Act::Join(l.m.clone())
                    }
                }
            }
        }
        self.drag.update(
            &mut self.scroll,
            i.buttons,
            if press { 1 } else { 0 },
            m,
            press && in_area,
            i.taken,
            area,
            None,
            dt,
        );
        if in_area && i.wheel != 0.0 && free {
            let t = self.scroll.target();
            self.scroll
                .go((t - i.wheel * 100.0 * 0.5).clamp(0.0, self.scroll.max), 0.0)
        }
        if self.drag.grab.is_none() {
            self.scroll.step(dt)
        }
        (sounds, act)
    }

    /// `blackness`: the screen's own sprites darken toward black by this much (stable's 0.6 while joining / creating a game); the
    /// match list, the filters and the dialogs keep their colours.
    pub fn draw(
        &mut self,
        cv: &mut Canvas,
        now: f64,
        matches: &[Listed],
        user: &dyn Fn(i32) -> Option<UserInfo>,
        blackness: f32,
    ) {
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let vw = crate::width_scaled(cv.w as f32 / r);
        let first = cv.cmds.len();
        let a = 1.0;
        if let Some(img) = self.texts.img(&self.l["Lobby_Header"], 24.0, 0, true, h) {
            put(cv, &img, (0.0, 0.0), (0.0, 0.0), WHITE, a)
        }
        if let Some(img) = self.texts.img(&self.header2, 12.0, 0, true, h) {
            put(cv, &img, (170.0, 8.0), (0.0, 0.0), WHITE, a)
        }
        cv.rect(
            0.0,
            40.0 * r,
            vw * r,
            321.0 * r,
            [0.0; 3],
            180.0 / 255.0,
            false,
        );
        // tabs: from the right (tab 0 is on top), the selected one above them all, white with black text
        if let Some(t) = self.tab.clone() {
            let mut order: Vec<usize> = (0..5).rev().collect();
            order.sort_by_key(|&k| k as i32 - 1 == self.filters.mode);
            for k in order {
                let label = if k == 0 {
                    self.l["Lobby_All"].clone()
                } else {
                    MODE_NAMES[k - 1].to_string()
                };
                let (x, y) = (50.0 + 74.0 * k as f32, 32.0);
                let cur = k as i32 - 1 == self.filters.mode;
                let (on, at) = self.tabs_hov[k];
                let p = ((now - at) / 80.0).clamp(0.0, 1.0) as f32;
                let hv = [240.0, 70.0, 110.0];
                let col = if cur {
                    WHITE
                } else {
                    std::array::from_fn(|j| {
                        (CRIMSON[j] as f32
                            + (hv[j] - CRIMSON[j] as f32) * if on { p } else { 1.0 - p })
                            as u8
                    })
                };
                let k1 = 0.625 / t.scale as f32;
                let (tw, th) = (t.img.w as f32 * k1, t.img.h as f32 * k1);
                cv.cmds.push(Cmd::Sprite {
                    img: t.img.clone(),
                    cx: (x - 70.0 * 0.625 + tw / 2.0) * r,
                    cy: (y - 12.0 * 0.625 + th / 2.0) * r,
                    w: tw * r,
                    h: th * r,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: col.map(|v| v as f32 / 255.0),
                    alpha: a,
                    additive: false,
                });
                if let Some(img) = self.texts.img(&label, 12.0, 1, !cur, h) {
                    put(
                        cv,
                        &img,
                        (x, y),
                        (0.5, 0.5),
                        if cur { [0; 3] } else { WHITE },
                        a,
                    )
                }
            }
        }
        for b in &self.buttons {
            b.draw(cv, &self.caps, &mut self.texts, now, a)
        }
        let na = self.no_matches.at(now);
        if na > 0.0 {
            if let Some(img) =
                self.texts
                    .img_wrapped(&self.no_matches_text, 18.0, 1, false, h, Some(400.0))
            {
                put(cv, &img, (vw / 2.0, 180.0), (0.5, 0.5), WHITE, na)
            }
        }
        if blackness > 0.0 {
            for c in &mut cv.cmds[first..] {
                match c {
                    Cmd::Sprite { tint: t, .. } => *t = t.map(|v| v * (1.0 - blackness)),
                    Cmd::Tris { rgb, .. } => *rgb = rgb.map(|v| v * (1.0 - blackness)),
                    _ => {}
                }
            }
        }
        // the rows, clipped to the list
        cv.cmds
            .push(Cmd::Clip(Some([0.0, 75.0 * r, vw * r, 291.0 * r])));
        let rows: Vec<usize> = (0..self.rows.len()).collect();
        for k in rows {
            let al = self.rows[k].alpha.at(now);
            if al <= 0.0 {
                continue;
            }
            let id = self.rows[k].id;
            let Some(mm) = matches.iter().find(|l| l.m.id == id).map(|l| l.m.clone()) else {
                continue;
            };
            let y = 75.0 + self.rows[k].y(now) - self.scroll.pos;
            if y > 291.0 || y + 49.0 < 75.0 {
                continue;
            }
            self.draw_row(cv, k, &mm, (3.0, y), vw, al, user, now);
        }
        cv.cmds.push(Cmd::Clip(None));
        // the dialogs over everything
        self.forms.draw(cv, now);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &mut self,
        cv: &mut Canvas,
        k: usize,
        m: &Match,
        (x, y): (f32, f32),
        vw: f32,
        a: f32,
        user: &dyn Fn(i32) -> Option<UserInfo>,
        now: f64,
    ) {
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let row = &self.rows[k];
        // the background: its colour at alpha 25 (50 while hovered, 100 ms), times the sprite's fade
        let hp = prog(now, row.hov.1, 100.0);
        let ca = if row.hov.0 {
            25.0 + 25.0 * hp
        } else {
            50.0 - 25.0 * if row.hov.1 == f64::MIN { 1.0 } else { hp }
        };
        cv.rect(
            x * r,
            y * r,
            (x + vw - 15.0) * r,
            (y + 48.0) * r,
            row.bg.map(f32::from),
            ca / 255.0 * a,
            false,
        );
        if let Some(s) = &self.mode_icons[m.mode as usize & 3] {
            sprite_tl(cv, s, (x, y + 3.0), 1.0, WHITE, a)
        }
        if m.password_required() {
            if let Some(s) = &self.lock {
                sprite_tl(cv, s, (x + 3.0, y + 5.0), 1.0, WHITE, a)
            }
        }
        let grey = if m.in_progress { GRAY } else { WHITE };
        let left1 = format!(
            "{} ({})\n{} / {} ",
            MODE_NAMES[m.mode as usize & 3],
            TEAM_TYPES[m.team_type as usize & 3].to_lowercase(),
            m.used(),
            m.open()
        );
        if let Some(img) = self.texts.img(&left1, 12.0, 1, true, h) {
            put(cv, &img, (x + 20.0, y), (0.0, 0.0), grey, a)
        }
        let ranks: Vec<i32> = m
            .user
            .iter()
            .filter(|&&id| id >= 0)
            .filter_map(|&id| user(id))
            .map(|u| u.rank)
            .collect();
        if let Some(img) = self.texts.img(&rank_line(&ranks), 11.0, 0, true, h) {
            put(cv, &img, (x + 56.0, y + 13.0), (0.0, 0.0), WHITE, a)
        }
        let right1 = format!(
            "{} {}",
            m.name,
            if m.in_progress {
                self.l["LobbyMatch_InProgress"].as_str()
            } else {
                ""
            }
        );
        if let Some(img) = self.texts.img(&right1, 12.0, 1, true, h) {
            put(cv, &img, (x + 240.0, y), (0.0, 0.0), grey, a)
        }
        let mods = crate::modselect::format_mods(m.mods as i32, m.mode as i32, true);
        let right2 = if m.beatmap_md5.is_empty() {
            self.l["LobbyMatch_ChangingBeatmap"].clone()
        } else {
            format!(
                "{}{}",
                if mods.is_empty() {
                    String::new()
                } else {
                    format!("({mods}) ")
                },
                m.beatmap_name
            )
        };
        if let Some(img) = self.texts.img(&right2, 11.0, 0, true, h) {
            put(
                cv,
                &img,
                (x + 240.0, y + 11.0),
                (0.0, 0.0),
                [255, 215, 109],
                a,
            )
        }
        // slots: the host's at +(210, 24) (OrangeRed, full size), the others in a row from +(251.4, 34.4), 33 apart (0.75 × on 4:3
        // when a slot past the eighth is open)
        let size = if self.vw <= 640.0 && m.above_eight() {
            0.75
        } else {
            1.0
        };
        if let Some(bg) = self.avatar_bg.clone() {
            sprite(
                cv,
                &bg,
                (x + 210.0) * r,
                (y + 24.0) * r,
                r,
                0.625,
                0.0,
                (ORANGE_RED[0], ORANGE_RED[1], ORANGE_RED[2]),
                a,
                false,
            );
            for (n, s) in row.slots.iter().enumerate() {
                let sa = s.2.at(now).min(a);
                if sa <= 0.0 {
                    continue;
                }
                sprite(
                    cv,
                    &bg,
                    (x + n as f32 * 33.0 * size + 251.4) * r,
                    (y + 34.4) * r,
                    r,
                    0.625 * 0.58 * size,
                    0.0,
                    (s.0[0], s.0[1], s.0[2]),
                    sa,
                    false,
                );
            }
        }
        // avatars fit 63 / 36 texels (`LoadAvatarInto`'s max dimension, × 0.625 on screen); a picture coming in grows from 0 over
        // 200 ms (ease out) and fades in over 500 (200 while the row is filtered out)
        let mut n = 0;
        let filtered = self.rows[k].filtered;
        for i in 0..SLOTS {
            let id = m.user[i];
            let (pos, fit, at) = if id == m.host {
                ((x + 210.0, y + 24.0), 63.0 * 0.625, 0)
            } else {
                let p = (x + n as f32 * 33.0 * size + 251.4, y + 34.4);
                n += 1;
                if n > SLOTS - 1 {
                    break;
                }
                (p, 36.0 * 0.625 * size, n)
            };
            if id < 0 {
                continue;
            }
            let av = &mut self.rows[k].avatars[at];
            if av.0 != id {
                *av = (id, f64::NAN)
            }
            if let Some(img) = user(id).and_then(|u| u.avatar) {
                if av.1.is_nan() {
                    av.1 = now
                }
                let (grow, a) = (
                    ease_out(prog(now, av.1, 200.0)),
                    a * prog(now, av.1, if filtered { 200.0 } else { 500.0 }),
                );
                let k = fit * grow / img.w.max(img.h) as f32;
                let (aw, ah) = (img.w as f32 * k, img.h as f32 * k);
                cv.cmds.push(Cmd::Sprite {
                    img,
                    cx: pos.0 * r,
                    cy: pos.1 * r,
                    w: aw * r,
                    h: ah * r,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: a,
                    additive: false,
                });
            }
        }
    }
}

impl Forms {
    pub(crate) fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        Self {
            texts: Texts::new(res),
            caps: button_caps(skin),
            boxes: Checkbox::boxes(skin),
            form: None,
            fading: vec![],
            vw: 640.0,
        }
    }

    pub(crate) fn open(&mut self, form: Form, top: f32, ok: &str, now: f64) {
        let x = crate::half_width_scaled(self.vw) - 230.0;
        let buttons = [
            Button::new(format!("1. {ok}"), LIME_GREEN, x, top, 460.0, 40.0),
            Button::new("2. Cancel".into(), LIGHT_GRAY, x, top + 50.0, 460.0, 40.0),
        ];
        if let Some(mut f) = self.form.take() {
            f.closed = Some(now);
            self.fading.push(f)
        }
        self.form = Some(Shown {
            form,
            at: now,
            buttons,
            closed: None,
        });
    }

    /// `ChangePasswordDialog`: the password box (with the old one) and OK / Cancel.
    pub(crate) fn change_password(&mut self, now: f64, old: &str) {
        let mut password = TextBox::new(old, (150.0, 120.0), 450.0, 16.0);
        password.focused = true;
        self.open(Form::Password { password }, 180.0, "OK", now);
    }

    pub(crate) fn is_open(&self) -> bool {
        self.form.is_some()
    }

    pub(crate) fn close(&mut self, now: f64) {
        if let Some(mut f) = self.form.take() {
            f.closed = Some(now);
            self.fading.push(f)
        }
    }

    pub(crate) fn update(
        &mut self,
        now: f64,
        i: &In,
        m: (f32, f32),
        press: bool,
        release: bool,
        sounds: &mut Vec<&'static str>,
    ) -> Act {
        let Some(s) = self.form.as_mut() else {
            return Act::None;
        };
        let mut ok = i.enter;
        let mut cancel = i.escape;
        for (k, b) in s.buttons.iter_mut().enumerate() {
            // the dialog's buttons slide in like a pDialog's
            let dx = if k == 0 { 40.0 } else { -40.0 }
                * (1.0 - out_bounce(prog(now, s.at + 60.0 * k as f64, 800.0)));
            b.rect[0] = crate::half_width_scaled(self.vw) - 230.0 + dx;
            if b.update(now, m, press, release, true, sounds) {
                if k == 0 {
                    ok = true
                } else {
                    cancel = true
                }
            }
        }
        match &mut s.form {
            Form::Create {
                name,
                name_reset,
                use_password,
                public_history,
                password,
                players,
                password_shown,
            } => {
                let (_, took) = players.update(now, m, press, sounds);
                if press && !took {
                    if name.hit(m) {
                        (name.focused, password.focused) = (true, false)
                    } else if password_shown.0 && password.hit(m) {
                        (name.focused, password.focused) = (false, true)
                    }
                }
                if release && !took {
                    if use_password.hit(m, 200.0) {
                        use_password.click(now, sounds);
                        *password_shown = (use_password.on, now);
                        if use_password.on {
                            (name.focused, password.focused) = (false, true)
                        }
                    } else if password_shown.0 && public_history.hit(m, 250.0) {
                        public_history.click(now, sounds)
                    }
                }
                // the first edit replaces the default name (`ResetTextOnEdit`); an emptied name comes back on commit
                if name.focused
                    && std::mem::take(name_reset)
                    && i.edits.iter().any(|e| !e.text.is_empty())
                {
                    name.text.clear()
                }
                name.typed(i.edits);
                password.typed(i.edits);
                if cancel {
                    self.close(now);
                    return Act::None;
                }
                if ok {
                    if use_password.on && password.text.is_empty() {
                        return Act::Notify(
                            "Enter a password before attempting to start the game...".into(),
                        );
                    }
                    let name = if name.text.is_empty() {
                        "Game".into()
                    } else {
                        name.text.clone()
                    };
                    return Act::Create {
                        name,
                        password: use_password.on.then(|| password.text.clone()),
                        public_history: !use_password.on || public_history.on,
                        slots: players.selected.unwrap_or(8) as usize,
                    };
                }
            }
            Form::Password { password } => {
                password.typed(i.edits);
                if ok || cancel {
                    let pw = password.text.clone();
                    self.close(now);
                    return Act::NewPassword(pw);
                }
            }
            Form::Join { info, password } => {
                password.typed(i.edits);
                if cancel {
                    self.close(now);
                    return Act::None;
                }
                if ok {
                    if password.text.is_empty() {
                        return Act::Notify(
                            "Enter a password before attempting to start the game...".into(),
                        );
                    }
                    let (info, pw) = (info.clone(), password.text.clone());
                    self.close(now);
                    return Act::JoinWithPassword(info, pw);
                }
            }
        }
        Act::None
    }

    pub(crate) fn draw(&mut self, cv: &mut Canvas, now: f64) {
        self.fading
            .retain(|f| f.closed.is_some_and(|t| now - t < 300.0));
        let forms: Vec<usize> = (0..self.fading.len()).collect();
        for k in forms {
            let f = self.fading.remove(k);
            self.draw_one(cv, &f, now);
            self.fading.insert(k, f)
        }
        if let Some(f) = self.form.take() {
            self.draw_one(cv, &f, now);
            self.form = Some(f)
        }
    }

    fn draw_one(&mut self, cv: &mut Canvas, s: &Shown, now: f64) {
        let (w, h, r) = (cv.w as f32, cv.h as f32, cv.h as f32 / 480.0);
        let close = s.closed.map_or(1.0, |t| 1.0 - prog(now, t, 120.0));
        let base = prog(now, s.at, 300.0) * close;
        let (title, bg) = match &s.form {
            Form::Create { .. } => ("Create New Game...", [0.0; 3]),
            Form::Join { .. } => (
                "Joining this game requires a password...",
                [15.0, 59.0, 87.0],
            ),
            Form::Password { .. } => ("Enter a new password...", [15.0, 59.0, 87.0]),
        };
        cv.rect(0.0, 0.0, w, h, bg, 200.0 / 255.0 * base, false);
        if let Some(img) = self.texts.img(title, 24.0, 0, true, h) {
            put(cv, &img, (2.0, 2.0), (0.0, 0.0), WHITE, base)
        }
        let label = |l: &mut Self, cv: &mut Canvas, t: &str, y: f32, a: f32| {
            if let Some(img) = l.texts.img(t, 16.0, 0, true, h) {
                put(cv, &img, (30.0, y), (0.0, 0.0), WHITE, a)
            }
        };
        match &s.form {
            Form::Create {
                name,
                use_password,
                public_history,
                password,
                players,
                password_shown,
                ..
            } => {
                label(self, cv, "Game Name:", 100.0, base);
                name.draw(cv, &mut self.texts, now, base);
                use_password.draw(
                    cv,
                    now,
                    (&self.boxes.0, &self.boxes.1),
                    &mut self.texts,
                    base,
                );
                let pa = if password_shown.0 {
                    prog(now, password_shown.1, 50.0)
                } else if password_shown.1 == f64::MIN {
                    0.0
                } else {
                    1.0 - prog(now, password_shown.1, 50.0)
                } * base;
                if pa > 0.0 {
                    public_history.draw(
                        cv,
                        now,
                        (&self.boxes.0, &self.boxes.1),
                        &mut self.texts,
                        pa,
                    );
                    label(self, cv, "Password:", 160.0, pa);
                    password.draw(cv, &mut self.texts, now, pa);
                }
                label(self, cv, "Max Players:", 190.0, base);
                for b in &s.buttons {
                    let ba = ease_out(prog(now, s.at, 800.0)) * close;
                    b.draw(cv, &self.caps, &mut self.texts, now, ba)
                }
                players.draw(cv, now, &mut self.texts, base);
            }
            Form::Join { password, .. } | Form::Password { password } => {
                label(self, cv, "Password:", 120.0, base);
                password.draw(cv, &mut self.texts, now, base);
                for b in &s.buttons {
                    let ba = ease_out(prog(now, s.at, 800.0)) * close;
                    b.draw(cv, &self.caps, &mut self.texts, now, ba)
                }
            }
        }
        let _ = r;
    }
}

/// A sprite at virtual (x, y) by its top-left corner, `scale` × its 0.625 size.
pub(crate) fn sprite_tl(
    cv: &mut Canvas,
    s: &Sp,
    (x, y): (f32, f32),
    scale: f32,
    rgb: [u8; 3],
    alpha: f32,
) {
    let r = cv.h as f32 / 480.0;
    let k = 0.625 / s.scale as f32 * scale;
    let (w, h) = (s.img.w as f32 * k, s.img.h as f32 * k);
    cv.cmds.push(Cmd::Sprite {
        img: s.img.clone(),
        cx: (x + w / 2.0) * r,
        cy: (y + h / 2.0) * r,
        w: w * r,
        h: h * r,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: rgb.map(|v| v as f32 / 255.0),
        alpha,
        additive: false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_lines_like_stable() {
        assert_eq!(rank_line(&[1234]), "rank: 1,234");
        assert_eq!(rank_line(&[50, 1234]), "rank: 50 - 1,234");
        // an unranked player: "?" for the top
        assert_eq!(rank_line(&[0, 1234]), "rank: 1,234 - ?");
        assert_eq!(rank_line(&[0]), "rank:  ?");
        // nobody known: the starting values, 1,000,000 and 0 (printed as nothing)
        assert_eq!(rank_line(&[]), "rank: 1,000,000 - ");
    }
}
