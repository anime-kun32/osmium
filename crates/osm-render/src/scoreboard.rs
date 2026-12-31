//! The in-game leaderboard (stable's Player scoreboard): the map's local scores and the player's live score as rows down the left
//! side, re-sorted whenever the score changes, at most 6 shown (the leader, then the rows around the player). Shown with the
//! ScoreboardVisible option (or when watching) and during breaks; Tab (ToggleScoreboard) flips it. All in virtual units (480 high),
//! on the game clock (wall ms).
use crate::draw::{Canvas, Cmd};
use crate::skinned::{ease_out, sprite, text_layout, Sp, Sprites};
use osm_assets::{Image, Resources, SkinLookup};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

/// A saved score shown on the board.
#[derive(Clone, Debug, Default)]
pub struct Saved {
    pub name: String,
    pub score: i32,
    pub max_combo: i32,
    /// its rank text (the online place, or the song select list position for local scores)
    pub rank: i32,
    /// background colour with alpha byte instead of the default (friends, the personal best)
    pub colour: Option<[f32; 4]>,
    /// the player's own online score: keeps its rank text and full alpha
    pub fixed_rank: bool,
    /// it is the separately sent personal best (not one of the listed scores)
    pub personal_best: bool,
}

/// How rank texts update (stable's `Reposition`): `blank_low` (an online ranking other than Friends) leaves rows below the known
/// list without a number; `replay` / `auto`: watching a replay / Auto (which list length counts as known).
#[derive(Clone, Copy, Debug, Default)]
pub struct Ranks {
    pub blank_low: bool,
    pub replay: bool,
    pub auto: bool,
}

/// A linear (`out`: quadratic ease-out) tween from `from` at `t0` to `to` over `ms`.
#[derive(Clone, Copy, Debug)]
struct Tween<T> {
    from: T,
    to: T,
    t0: f64,
    ms: f64,
    out: bool,
}

trait Lerp: Copy {
    fn lerp(self, b: Self, k: f32) -> Self;
}
impl Lerp for f32 {
    fn lerp(self, b: f32, k: f32) -> f32 {
        self + (b - self) * k
    }
}
impl Lerp for (f32, f32) {
    fn lerp(self, b: Self, k: f32) -> Self {
        (self.0.lerp(b.0, k), self.1.lerp(b.1, k))
    }
}
impl Lerp for [f32; 4] {
    fn lerp(self, b: Self, k: f32) -> Self {
        std::array::from_fn(|i| self[i].lerp(b[i], k))
    }
}

impl<T: Lerp> Tween<T> {
    fn fixed(v: T) -> Self {
        Self {
            from: v,
            to: v,
            t0: 0.0,
            ms: 0.0,
            out: false,
        }
    }
    fn at(&self, now: f64) -> T {
        let k = if self.ms <= 0.0 {
            1.0
        } else {
            ((now - self.t0) / self.ms).clamp(0.0, 1.0) as f32
        };
        self.from
            .lerp(self.to, if self.out { ease_out(k) } else { k })
    }
    /// A new tween from the current value.
    fn to(&mut self, v: T, now: f64, ms: f64, out: bool) {
        *self = Self {
            from: self.at(now),
            to: v,
            t0: now,
            ms,
            out,
        }
    }
}

struct Entry {
    name: String,
    score: i32,
    combo: i32,
    rank: i32,
    /// the player's own row (its colour and the explosions when it moves up)
    tracking: bool,
    order: usize,
    /// keeps its rank text and alpha (the player's own online score); is the sent personal best
    fixed_rank: bool,
    personal_best: bool,
    /// background colour with its alpha byte (multiplies the sprite alpha when 1..254)
    colour: Tween<[f32; 4]>,
    pos: Tween<(f32, f32)>,
    alpha: Tween<f32>,
    /// shown (in one of the 6 slots); the alpha it fades to when shown (dimmer further down)
    visible: bool,
    target: f32,
    /// the name as drawn: cut to fit (once, the first time it shows)
    label: String,
    name_fixed: bool,
    /// a match row (stable's extended entry), else None
    vs: Option<VsEntry>,
}

/// A match player's row: slot, team (0 neutral, 1 blue, 2 red: red rows sit on the right), still passing (else the name turns red
/// and the row sorts last), the last score frame's accuracy / current combo / counts, the avatar, the skip mark (shown since, hidden
/// since) and the latest hit icon.
struct VsEntry {
    slot: u8,
    team: u8,
    passing: bool,
    name_colour: Tween<[f32; 4]>,
    mods: i32,
    frame: Option<osm_db::ScoreFrame>,
    acc: f32,
    avatar: Option<Arc<Image>>,
    skip: Option<(f64, Option<f64>)>,
    hit: Option<Hit>,
}

/// A hit icon by a row's avatar (`hit<n>` / `mania-hit<n>`): its name, start, miss or not, and where it was left when a newer one took
/// over (it then fades out over 100 ms unless it was a miss).
#[derive(Clone)]
struct Hit {
    name: String,
    t0: f64,
    miss: bool,
    right: bool,
    left: Option<((f32, f32), f64)>,
}

/// A match player for the board.
pub struct VsRow {
    pub slot: u8,
    pub name: String,
    pub team: u8,
    pub mods: i32,
}

/// How a match's board scores and sorts: the win condition (0 score, 1 accuracy, 2 combo, 3 ScoreV2), the play mode, and whether
/// it's a team match (team VS or tag team VS: the team overlay).
#[derive(Clone, Copy)]
pub struct VsOpts {
    pub scoring: u8,
    pub mode: u8,
    pub team: bool,
}

/// Team VS's overlay (stable's `TeamplayOverlay`): "Blue Team" / "Red Team" over each side, each team's score (combo in a combo match,
/// accuracy in an accuracy one) rolling toward its value, and the yellow crown that slides toward the team in front.
struct TeamOverlay {
    /// the values the displays roll toward and show (score / combo, or accuracy · 100 rounded to 2 places), and their texts
    current: [f64; 2],
    shown: [f64; 2],
    text: [String; 2],
    /// the crown's offset from the centre, its pulse's start, who was in front last (`lastWinnerBlue`), when the play ended (`Hide`)
    metre: Tween<f32>,
    t0: f64,
    last_blue: Option<bool>,
    hidden: Option<f64>,
    crown: Option<Sp>,
}

/// The match board's own state: the options, an update waiting (a frame came in), the last re-sort, the "#n" text (and when it faded
/// out), the hit icons that were replaced, the hit icon sprites.
struct Vs {
    opts: VsOpts,
    pending: bool,
    last: f64,
    text: String,
    text_gone: Option<f64>,
    old_hits: Vec<Hit>,
    hits: HashMap<String, Sp>,
    skip: Option<Sp>,
    tag: Option<TagBoard>,
}

/// A tag match's board (stable's tag scoreboard): rows keep their order and show no place; the playing row is bright green, the rest
/// dark, and an arrow (`arrow-generic`, else `play-warningarrow`, half size, swinging 150 ↔ 170 right of the corner) points at it.
/// `red`: the own team is red (the arrow on the right, unflipped); the arrow's y and alpha; when its swing started.
struct TagBoard {
    arrow: Option<Sp>,
    red: bool,
    y: Tween<f32>,
    alpha: Tween<f32>,
    t0: f64,
}

const TAG_ACTIVE: [f32; 4] = [163.0, 222.0, 69.0, 160.0];
const TAG_INACTIVE: [f32; 4] = [89.0, 122.0, 36.0, 160.0];

impl Entry {
    fn new(name: &str, score: i32, combo: i32, rank: i32, tracking: bool, order: usize) -> Self {
        let colour = if tracking {
            [250.0, 250.0, 250.0, 100.0]
        } else {
            [31.0, 115.0, 153.0, 150.0]
        };
        Self {
            name: name.to_string(),
            score,
            combo,
            rank,
            tracking,
            order,
            fixed_rank: false,
            personal_best: false,
            colour: Tween::fixed(colour),
            pos: Tween::fixed((0.0, 0.0)),
            alpha: Tween::fixed(0.0),
            visible: false,
            target: 1.0,
            label: name.to_string(),
            name_fixed: false,
            vs: None,
        }
    }
}

/// A match row's room for its avatar (stable's `PositionOffset`).
const VS_OFFSET: f32 = 32.4;

/// The name cut to the row's width (stable: 90 units) with "...", once, the first time it shows.
fn cut_name(e: &mut Entry, width: f32, font: &Option<fontdue::Font>, h: f32) {
    let fits = |s: &str| {
        font.as_ref()
            .and_then(|f| crate::select::text_image(f, s, 14.0 * h / 768.0 * 4.0 / 3.0))
            .is_none_or(|i| i.w as f32 / (h / 480.0) <= width)
    };
    let mut cut = false;
    while !e.label.is_empty() && !fits(&e.label) {
        e.label.pop();
        cut = true
    }
    if cut {
        e.label.push_str("...")
    }
    e.name_fixed = true;
}

/// `Passing`: the name fades to white or (236, 39, 81) over 150 ms.
fn set_passing(v: &mut VsEntry, passing: bool, now: f64) {
    if v.passing == passing {
        return;
    }
    v.passing = passing;
    v.name_colour.to(
        if passing {
            [255.0; 4]
        } else {
            [236.0, 39.0, 81.0, 255.0]
        },
        now,
        150.0,
        false,
    );
}

/// `{0:n}`: grouped, two decimals.
fn two_places(v: f64) -> String {
    let s = format!("{v:.2}");
    let (int, frac) = s.split_once('.').unwrap_or((&s, "00"));
    let n: i32 = int.parse().unwrap_or(0);
    format!("{}.{frac}", if n == 0 { "0".into() } else { grouped(n) })
}

/// A hit icon's (alpha, scale) (stable's transformations with `HitFadeIn` 120, `PostEmpt` 500, `HitFadeOut` 600): a miss fades in
/// over 120 ms shrinking 0.6 → 0.4 over 168, out over [250, 1100]; others fade in over 120, grow 0.2 → 0.4 over 96, drop to 0.3 at 120
/// growing to 0.35 at 168, out over [500, 850]. Replaced (not a miss): out over 100 ms from where it was.
fn hit_look(h: &Hit, now: f64) -> (f32, f32) {
    let at = |t: f64| -> (f32, f32) {
        let t = t as f32;
        let fade_in = (t / 120.0).clamp(0.0, 1.0);
        if h.miss {
            (
                fade_in.min(1.0 - ((t - 250.0) / 850.0).clamp(0.0, 1.0)),
                0.6 - 0.2 * (t / 168.0).clamp(0.0, 1.0),
            )
        } else {
            let sc = if t < 96.0 {
                0.2 + 0.2 * (t / 96.0).max(0.0)
            } else if t < 120.0 {
                0.4
            } else {
                0.3 + 0.05 * ((t - 120.0) / 48.0).min(1.0)
            };
            (fade_in.min(1.0 - ((t - 500.0) / 350.0).clamp(0.0, 1.0)), sc)
        }
    };
    match h.left {
        Some((_, tl)) if !h.miss => {
            let (a, sc) = at(tl - h.t0);
            (a * (1.0 - ((now - tl) / 100.0) as f32).clamp(0.0, 1.0), sc)
        }
        _ => at(now - h.t0),
    }
}

/// "#,#": digits grouped by commas, empty for 0.
fn grouped(v: i32) -> String {
    let s = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c)
    }
    if v == 0 {
        String::new()
    } else if v < 0 {
        format!("-{out}")
    } else {
        out
    }
}

pub struct Scoreboard {
    entries: Vec<Entry>,
    top_left: (f32, f32),
    pub always_visible: bool,
    /// the board's layer alpha and the 60 Hz tick it steps on
    alpha: f32,
    tick_acc: f64,
    last_now: f64,
    last_tracking_pos: usize,
    input_count: usize,
    ranks: Ranks,
    /// (start, position) of each "moved up" burst; the status line and when it was shown
    bursts: Vec<(f64, (f32, f32), bool)>,
    status: Option<(String, f64)>,
    bg: Option<Sp>,
    explosion: [Option<Sp>; 2],
    fonts: [Option<fontdue::Font>; 3],
    text: RefCell<HashMap<(String, u32, bool), Option<Arc<Image>>>>,
    /// rows shown and the row's width (virtual units): stable's 6 and 90, or what a lazer skin layout's box holds (`fit_layout`)
    rows: usize,
    width: f32,
    vs: Option<Vs>,
    /// on the versus results screen: the rows' backgrounds take origin (26, 20), hovering one turns it yellow-green (row, since)
    results: bool,
    hover: Option<(u8, f64)>,
    team: Option<TeamOverlay>,
}

const SHOWN: usize = 6;
/// stable's row width: names are cut to it, the rank number and combo end 8 short of it
const WIDTH: f32 = 90.0;
/// lazer's leaderboard: rows start this far in from the box's left edge (the panels' shear + elastic lenience), and its default box
const LAZER_INSET: f32 = 38.0 * 0.2 + 10.0;
const LAZER_BOX: (f32, f32) = (260.0 + LAZER_INSET, 300.0);
const SPACING: f32 = 36.0;
/// lazer's leaderboard row pitch in its HUD units
const LAZER_ROW: f32 = 38.0 + 2.5;

impl Scoreboard {
    /// The board for a play (`Player.InitializeOnlineData`): None without saved scores. `player`: the live row's name;
    /// `visible`: AlwaysVisible (ScoreboardVisible, or watching); `status`: the toggle hint shown when visible.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        skin: &SkinLookup,
        res: &[&Resources],
        player: &str,
        saved: Vec<Saved>,
        ranks: Ranks,
        top_left: (f32, f32),
        visible: bool,
        status: Option<String>,
        now: f64,
        h: f32,
    ) -> Option<Self> {
        if saved.is_empty() {
            return None;
        }
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let builtin = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let fonts = [font("Aller"), font("Aller_Lt"), font("Aller_Bd")];
        // non-Latin names need fallback fonts (fontconfig + font files, up to ~100 ms each): find them off the game thread now, not
        // when the row first shows mid-play
        let foreign: Vec<String> = saved
            .iter()
            .map(|s| &s.name)
            .chain([&player.to_string()])
            .filter(|n| !n.is_ascii())
            .cloned()
            .collect();
        if let (Some(f), false) = (&fonts[0], foreign.is_empty()) {
            crate::select::warm_fallback_fonts(f.clone(), foreign);
        }
        let mut entries = vec![Entry::new(player, 0, 0, 0, true, 0)];
        // the listed scores (the personal best is added after them)
        let input_count = saved.iter().filter(|s| !s.personal_best).count();
        for (i, s) in saved.into_iter().enumerate() {
            let mut e = Entry::new(&s.name, s.score, s.max_combo, s.rank, false, i + 1);
            (e.fixed_rank, e.personal_best) = (s.fixed_rank, s.personal_best);
            if let Some(c) = s.colour {
                e.colour = Tween::fixed(c)
            }
            entries.push(e);
        }
        let mut b = Self {
            entries,
            top_left,
            always_visible: visible,
            alpha: 0.0,
            tick_acc: 0.0,
            last_now: now,
            last_tracking_pos: 0,
            input_count,
            ranks,
            bursts: vec![],
            status: None,
            bg: skin.find("menu-button-background").map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            }),
            explosion: [
                builtin("scoreboard-explosion-1"),
                builtin("scoreboard-explosion-2"),
            ],
            fonts,
            text: Default::default(),
            rows: SHOWN,
            width: WIDTH,
            vs: None,
            results: false,
            hover: None,
            team: None,
        };
        if let Some(s) = status {
            b.show_status(s, now)
        }
        b.reorder(now, h);
        Some(b)
    }

    /// A match's board (stable's versus Player): a row per playing slot (`me`: the own slot, tracked), `shown` rows (the slots in use;
    /// taiko 6), no leader row, ties share a place. Rows start 32.4 right of the corner to leave room for the avatars.
    #[allow(clippy::too_many_arguments)]
    pub fn versus(
        skin: &SkinLookup,
        res: &[&Resources],
        rows: Vec<VsRow>,
        me: u8,
        shown: usize,
        opts: VsOpts,
        top_left: (f32, f32),
        visible: bool,
        now: f64,
        h: f32,
    ) -> Option<Self> {
        let mut b = Self::new(
            skin,
            res,
            "",
            vec![Saved::default()],
            Ranks::default(),
            top_left,
            visible,
            None,
            now,
            h,
        )?;
        let input_count = rows.len();
        b.entries = rows
            .into_iter()
            .enumerate()
            .map(|(i, r)| {
                let mut e = Entry::new(&r.name, 0, 0, 0, r.slot == me, i);
                e.vs = Some(VsEntry {
                    slot: r.slot,
                    team: r.team,
                    passing: true,
                    name_colour: Tween::fixed([255.0; 4]),
                    mods: r.mods,
                    frame: None,
                    acc: 0.0,
                    avatar: None,
                    skip: None,
                    hit: None,
                });
                e
            })
            .collect();
        if !b.entries.iter().any(|e| e.tracking) {
            return None;
        }
        let find = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let mut hits = HashMap::new();
        for n in ["0", "50", "100", "300"] {
            for sfx in ["", "g", "k", "gk"] {
                let name = format!("hit{n}{sfx}");
                if let Some(sp) = find(&name) {
                    hits.insert(name, sp);
                }
            }
        }
        // (mania's first frame, `-0`, else the plain name)
        for n in ["0", "50", "100", "200", "300", "300g"] {
            let name = format!("mania-hit{n}");
            if let Some(sp) = find(&format!("{name}-0")).or_else(|| find(&name)) {
                hits.insert(name, sp);
            }
        }
        if opts.team {
            let crown = skin
                .find_in("lobby-crown", osm_assets::Source::Builtin)
                .map(|f| Sp {
                    img: Arc::new(f.img),
                    scale: f.scale,
                });
            let zero = if opts.scoring == 1 {
                "00.00%"
            } else {
                "00000000"
            };
            b.team = Some(TeamOverlay {
                current: [0.0; 2],
                shown: [0.0; 2],
                text: [zero.into(), zero.into()],
                metre: Tween::fixed(0.0),
                t0: now,
                last_blue: None,
                hidden: None,
                crown,
            });
        }
        b.vs = Some(Vs {
            opts,
            pending: false,
            last: f64::MIN,
            text: String::new(),
            text_gone: None,
            old_hits: vec![],
            hits,
            skip: find("multi-skipped"),
            tag: None,
        });
        (b.rows, b.input_count, b.last_tracking_pos) = (shown.max(1), input_count, 0);
        b.reorder(now, h);
        Some(b)
    }

    /// Makes a match's board a tag match's (`red`: the own team is red); no row is playing yet.
    pub fn into_tag(&mut self, skin: &SkinLookup, red: bool, now: f64, h: f32) {
        let builtin = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let Some(vs) = &mut self.vs else { return };
        vs.tag = Some(TagBoard {
            arrow: builtin("arrow-generic").or_else(|| builtin("play-warningarrow")),
            red,
            y: Tween::fixed(-100.0),
            alpha: Tween::fixed(1.0),
            t0: now,
        });
        self.reposition(now, h);
        self.tag_active(None, now);
    }

    /// The row playing now (`SetActivePlayer`; None: nobody): its background bright, the others dark (70 ms), the arrow moving to it
    /// over 100 ms and fading in over 50 (with nobody it fades out over 500).
    pub fn tag_active(&mut self, slot: Option<u8>, now: f64) {
        let mut y = None;
        for e in &mut self.entries {
            let on = slot.is_some() && e.vs.as_ref().map(|v| v.slot) == slot;
            if on {
                y = Some(e.pos.to.1)
            }
            e.colour
                .to(if on { TAG_ACTIVE } else { TAG_INACTIVE }, now, 70.0, false);
        }
        let Some(t) = self.vs.as_mut().and_then(|v| v.tag.as_mut()) else {
            return;
        };
        match y {
            Some(y) => {
                t.y.to(y + SPACING / 2.0 - 6.0, now, 100.0, true);
                t.alpha.to(1.0, now, 50.0, false)
            }
            None => t.alpha.to(0.0, now, 500.0, false),
        }
    }

    /// Everyone plays (a spinner, `SetActiveAll`): every row bright.
    pub fn tag_active_all(&mut self, now: f64) {
        for e in &mut self.entries {
            e.colour.to(TAG_ACTIVE, now, 70.0, false)
        }
    }

    /// The "#n" text's place shows this instead (a tag match: the playing player's name).
    pub fn vs_set_text(&mut self, s: String) {
        if let Some(vs) = &mut self.vs {
            vs.text = s
        }
    }

    fn vs_row(&mut self, slot: u8) -> Option<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|e| e.vs.as_ref().is_some_and(|v| v.slot == slot))
    }

    /// A player's score frame (`HandleUpdate`): the row's score, its colour by HP (grey once not passing), passing, and a hit icon for
    /// what changed since the last frame. The board re-sorts on its next update.
    pub fn vs_frame(&mut self, slot: u8, f: &osm_db::ScoreFrame, now: f64) {
        self.row_frame(slot, f, now);
        self.team_scores(now);
    }

    fn row_frame(&mut self, slot: u8, f: &osm_db::ScoreFrame, now: f64) {
        let Some(vs) = &mut self.vs else { return };
        vs.pending = true;
        let mode = vs.opts.mode;
        let mut replaced = None;
        let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| e.vs.as_ref().is_some_and(|v| v.slot == slot))
        else {
            return;
        };
        let v = e.vs.as_mut().unwrap();
        let score = crate::ranking::Score {
            n300: f.n300 as i32,
            n100: f.n100 as i32,
            n50: f.n50 as i32,
            geki: f.geki as i32,
            katu: f.katu as i32,
            miss: f.miss as i32,
            mods: v.mods,
            taiko: mode == 1,
            catch: mode == 2,
            mania: mode == 3,
            v2: v.mods & crate::modselect::SCORE_V2 != 0,
            ..Default::default()
        };
        v.acc = score.accuracy();
        let prev = v.frame.replace(f.clone());
        (e.score, e.combo) = (f.score, f.combo as i32);
        let a = e.colour.to[3];
        let colour = if !f.pass {
            Some([80.0, 80.0, 80.0, a])
        } else if f.hp > 0 {
            Some([(200i32 - f.hp as i32) as u8 as f32, 20.0, f.hp as f32, a])
        } else {
            None
        };
        if let (Some(c), false) = (colour, self.vs.as_ref().is_some_and(|v| v.tag.is_some())) {
            e.colour.to(c, now, 50.0, false)
        }
        set_passing(v, f.pass, now);
        let Some(p) = prev else { return };
        let total = |f: &osm_db::ScoreFrame| {
            f.n300 as i32
                + f.n100 as i32
                + f.n50 as i32
                + f.miss as i32
                + match mode {
                    2 => f.katu as i32,
                    3 => f.geki as i32 + f.katu as i32,
                    _ => 0,
                }
        };
        if total(f) == total(&p) {
            return;
        }
        let text = if mode == 3 {
            if f.n300 > p.n300 {
                "300"
            } else if f.n100 > p.n100 {
                "100"
            } else if f.n50 > p.n50 {
                "50"
            } else if f.geki > p.geki {
                "300g"
            } else if f.katu > p.katu {
                "200"
            } else {
                "0"
            }
            .to_string()
        } else {
            let mut t = if f.n300 > p.n300 {
                "300"
            } else if f.n100 > p.n100 {
                "100"
            } else if f.n50 > p.n50 {
                "50"
            } else {
                "0"
            }
            .to_string();
            if f.geki > p.geki {
                t.push('g')
            }
            if f.katu > p.katu {
                t.push('k')
            }
            t
        };
        if f.combo == 0 && p.combo == 0 {
            return;
        }
        let miss = text == "0";
        // one icon per frame, unless it's a miss
        if !miss && v.hit.as_ref().is_some_and(|h| h.t0 == now) {
            return;
        }
        let pos = e.pos.at(now);
        if let Some(old) = v.hit.take() {
            replaced = Some(Hit {
                left: Some(((pos.0 - 15.6, pos.1 + 12.51), now)),
                ..old
            })
        }
        v.hit = Some(Hit {
            name: format!("{}hit{text}", if mode == 3 { "mania-" } else { "" }),
            t0: now,
            miss,
            right: v.team == 2,
            left: None,
        });
        let vs = self.vs.as_mut().unwrap();
        vs.old_hits.retain(|h| now - h.t0 < 1200.0);
        vs.old_hits.extend(replaced);
    }

    /// Every one of `team`'s rows has stopped passing (`TeamFailed`; true for a team with nobody in it).
    pub fn team_failed(&self, team: u8) -> bool {
        !self
            .entries
            .iter()
            .filter_map(|e| e.vs.as_ref())
            .any(|v| v.team == team && v.passing)
    }

    /// The team in front (`TeamplayOverlay.winner`): 1 blue, 2 red (red on a tie).
    pub fn team_winner(&self) -> u8 {
        let Some(t) = &self.team else { return 0 };
        if t.current[0] > t.current[1] {
            1
        } else {
            2
        }
    }

    /// `UpdateScores`, after each score frame: the teams' totals (score of the rows still passing, or their current combo; accuracy is
    /// every row's mean), who is in front (also when the other team has all failed) and the crown sliding 1000 ms (ease out) toward
    /// them, up to 300 from the centre; the "#n" text names the team in front whenever that changes.
    fn team_scores(&mut self, now: f64) {
        let (Some(vs), true) = (&self.vs, self.team.is_some()) else {
            return;
        };
        let scoring = vs.opts.scoring;
        let rows = |team: u8| {
            self.entries
                .iter()
                .filter_map(move |e| e.vs.as_ref().filter(|v| v.team == team).map(|v| (e, v)))
        };
        // shortcut: in a combo match stable reads a row's combo without checking it has a frame yet (and throws), a row without one counts 0
        let total = |team: u8| {
            rows(team)
                .filter(|(_, v)| v.frame.as_ref().is_none_or(|f| f.pass))
                .map(|(e, v)| {
                    if scoring == 2 {
                        v.frame.as_ref().map_or(0, |f| f.combo as i32)
                    } else {
                        e.score
                    }
                })
                .sum::<i32>()
        };
        let accuracy = |team: u8| {
            let (sum, n) = rows(team).fold((0.0f32, 0), |(s, n), (_, v)| {
                (s + if v.frame.is_some() { v.acc } else { 0.0 }, n + 1)
            });
            sum / n as f32
        };
        let (failed_blue, failed_red) = (self.team_failed(1), self.team_failed(2));
        let (blue_in_front, off) = if scoring == 1 {
            let (a, b) = (accuracy(1), accuracy(2));
            let t = self.team.as_mut().unwrap();
            t.current = [
                ((a * 100.0) as f64 * 100.0).round() / 100.0,
                ((b * 100.0) as f64 * 100.0).round() / 100.0,
            ];
            (
                a > b,
                if a > b {
                    -(300f32).min((a / b.max(1.0) - 1.0) * 300.0)
                } else {
                    (300f32).min((b / a.max(1.0) - 1.0) * 300.0)
                },
            )
        } else {
            let (a, b) = (total(1), total(2));
            self.team.as_mut().unwrap().current = [a as f64, b as f64];
            let blue = (a > b && !failed_blue) || failed_red;
            (
                blue,
                if blue {
                    -(300f32).min((a as f32 / b.max(1) as f32 - 1.0) * 100.0)
                } else {
                    (300f32).min((b as f32 / a.max(1) as f32 - 1.0) * 100.0)
                },
            )
        };
        let t = self.team.as_mut().unwrap();
        t.metre.to(off, now, 1000.0, true);
        if t.last_blue != Some(blue_in_front) {
            t.last_blue = Some(blue_in_front);
            let name = if self.team_winner() == 1 {
                "Blue"
            } else {
                "Red"
            };
            if let Some(vs) = &mut self.vs {
                vs.text = name.into()
            }
        }
    }

    /// The play closed (`TeamplayOverlay.Hide`): the team displays and every row vanish, the crown rises 20 over 1000 ms (ease out), the
    /// team names jump 20 up.
    pub fn team_hide(&mut self, now: f64) {
        let Some(t) = &mut self.team else { return };
        t.hidden.get_or_insert(now);
        t.metre = Tween::fixed(t.metre.at(now));
        for e in &mut self.entries {
            e.alpha = Tween::fixed(0.0)
        }
    }

    /// `HandlePlayerFailed`: the row stops passing.
    pub fn vs_failed(&mut self, slot: u8, now: f64) {
        if let Some(v) = self.vs_row(slot).and_then(|e| e.vs.as_mut()) {
            set_passing(v, false, now)
        }
    }

    /// `HandlePlayerSkipped`: the row's skip mark fades in over 100 ms.
    pub fn vs_skipped(&mut self, slot: u8, now: f64) {
        if let Some(v) = self.vs_row(slot).and_then(|e| e.vs.as_mut()) {
            v.skip = Some((now, None))
        }
    }

    /// The intro was skipped or its skip boundary passed: the skip marks fade out over 100 ms.
    pub fn vs_clear_skipped(&mut self, now: f64) {
        for v in self.entries.iter_mut().filter_map(|e| e.vs.as_mut()) {
            if let Some((_, gone @ None)) = &mut v.skip {
                *gone = Some(now)
            }
        }
    }

    /// `HandlePlayerLeft`: " [Quit]" after the name (as drawn), and the row stops passing.
    pub fn vs_left(&mut self, slot: u8, now: f64) {
        let Some(e) = self.vs_row(slot) else { return };
        e.label = e.label.replace(" [Quit]", "") + " [Quit]";
        set_passing(e.vs.as_mut().unwrap(), false, now);
    }

    /// A player's avatar arrived.
    pub fn vs_avatar(&mut self, slot: u8, img: Option<Arc<Image>>) {
        if let Some(v) = self.vs_row(slot).and_then(|e| e.vs.as_mut()) {
            if v.avatar.is_none() {
                v.avatar = img
            }
        }
    }

    /// The play passed (`OnCompletion`): the "#n" text fades out over 100 ms.
    pub fn vs_completed(&mut self, now: f64) {
        if let Some(vs) = &mut self.vs {
            vs.text_gone.get_or_insert(now);
        }
    }

    /// Recovered from a fail (`ResetRankingText`).
    pub fn vs_reset_text(&mut self) {
        if let Some(vs) = &mut self.vs {
            vs.text = "...".into()
        }
    }

    /// The places as they stand (slot, team, passing, accuracy, frame) in board order, for the results.
    pub fn vs_standings(&self) -> Vec<(u8, u8, bool, f32, Option<osm_db::ScoreFrame>)> {
        self.entries
            .iter()
            .filter_map(|e| {
                e.vs.as_ref()
                    .map(|v| (v.slot, v.team, v.passing, v.acc, v.frame.clone()))
            })
            .collect()
    }

    /// To the versus results screen (`RankingVs.InitializeSpecifics`): the corner moves to (W − 125, 120), every row shows, the layer
    /// at full alpha.
    pub fn to_results(&mut self, vw: f32, now: f64, h: f32) {
        (self.results, self.top_left, self.rows, self.alpha) = (
            true,
            (crate::width_scaled(vw) - 125.0, 120.0),
            self.entries.len().max(1),
            1.0,
        );
        // (the play's end faded the "#n" text)
        if let Some(vs) = &mut self.vs {
            vs.text_gone.get_or_insert(now);
        }
        self.reposition(now, h);
    }

    /// To the tag results screen (`RankingTagCoop.InitializeSpecifics`): the corner moves to (515, 120) (centred on a wide screen), the
    /// arrow goes, every row shows, the layer at full alpha.
    pub fn to_tag_results(&mut self, vw: f32, now: f64, h: f32) {
        self.to_results(vw, now, h);
        self.top_left = (515.0 + (crate::width_scaled(vw) - 640.0) / 2.0, 120.0);
        self.reposition(now, h);
        for e in &mut self.entries {
            e.pos = Tween::fixed(e.pos.to);
            e.alpha = Tween::fixed(e.alpha.to)
        }
    }

    /// The row (slot) under the mouse (virtual), its background's box with origin (26, 20).
    pub fn row_at(&self, m: (f32, f32), vw: f32, now: f64) -> Option<u8> {
        let bg = self.bg.as_ref()?;
        let k = 0.62 * 0.625;
        let (bw, bh) = (
            bg.img.w as f32 / bg.scale as f32 * k,
            bg.img.h as f32 / bg.scale as f32 * k,
        );
        let vw = crate::width_scaled(vw);
        // (a row faded out, as team VS's are on its results, takes no clicks)
        self.entries
            .iter()
            .rev()
            .filter(|e| e.visible && e.alpha.at(now) > 0.0)
            .find(|e| {
                let p = e.pos.at(now);
                let x0 = if e.vs.as_ref().is_some_and(|v| v.team == 2) {
                    vw - p.0
                } else {
                    p.0
                } - 26.0 * k;
                m.0 >= x0 && m.0 < x0 + bw && m.1 >= p.1 - 20.0 * k && m.1 < p.1 - 20.0 * k + bh
            })
            .and_then(|e| e.vs.as_ref().map(|v| v.slot))
    }

    /// The hovered row (`HoverEffect`: its first colour → yellow-green over 100 ms, and back).
    pub fn hover_row(&mut self, slot: Option<u8>, now: f64) {
        if self.hover.map(|h| h.0) == slot {
            return;
        }
        for (s, on) in self
            .hover
            .map(|h| (h.0, false))
            .into_iter()
            .chain(slot.map(|s| (s, true)))
        {
            if let Some(e) = self.vs_row(s) {
                let first = if e.tracking {
                    [250.0, 250.0, 250.0, 100.0]
                } else {
                    [31.0, 115.0, 153.0, 150.0]
                };
                e.colour.to(
                    if on {
                        [154.0, 205.0, 50.0, first[3]]
                    } else {
                        first
                    },
                    now,
                    100.0,
                    false,
                );
            }
        }
        self.hover = slot.map(|s| (s, now));
    }

    /// A row was clicked (`spriteBackground_OnClick`): the rows snap to their places, the clicked one slides 60 left over 600 ms.
    pub fn select_row(&mut self, slot: u8, now: f64, h: f32) {
        self.reposition(now, h);
        for e in &mut self.entries {
            e.pos = Tween::fixed(e.pos.to);
            e.alpha = Tween::fixed(e.alpha.to)
        }
        if let Some(e) = self.vs_row(slot) {
            let p = e.pos.to;
            e.pos.to((p.0 - 60.0, p.1), now, 600.0, true)
        }
    }

    /// The rows' (slot, total score) in board order.
    /// Every row's (slot, team, name, total score).
    pub fn vs_rows(&self) -> Vec<(u8, u8, String, i32)> {
        self.entries
            .iter()
            .filter_map(|e| {
                e.vs.as_ref()
                    .map(|v| (v.slot, v.team, e.name.clone(), e.score))
            })
            .collect()
    }

    pub fn vs_order(&self) -> Vec<(u8, i32)> {
        self.entries
            .iter()
            .filter_map(|e| e.vs.as_ref().map(|v| (v.slot, e.score)))
            .collect()
    }

    /// The own row's slot and its total score.
    pub fn vs_own(&self) -> Option<(u8, i32)> {
        self.entries
            .iter()
            .find(|e| e.tracking)
            .and_then(|e| e.vs.as_ref().map(|v| (v.slot, e.score)))
    }

    /// A row's avatar.
    pub fn vs_avatar_of(&self, slot: u8) -> Option<Arc<Image>> {
        self.entries.iter().find_map(|e| {
            e.vs.as_ref()
                .filter(|v| v.slot == slot)
                .and_then(|v| v.avatar.clone())
        })
    }

    /// The own row's place (ties shared).
    pub fn vs_place(&self) -> i32 {
        let mut place = 1;
        for (i, e) in self.entries.iter().enumerate() {
            if i > 0 && self.entries[i - 1].score != e.score {
                place += 1
            }
            if e.tracking {
                return place;
            }
        }
        place
    }

    /// One frame of a match's board (`PlayerVs.UpdateScoreboard`): the layer fades ±0.04 per 60 Hz tick (out once passed / failed, or
    /// outside breaks unless always visible); with a frame waiting and 1 s since the last, re-sort, but only from 10 s past the first
    /// object's end (until then the text says "..."; a team match's names the team in front instead of the own place).
    #[allow(clippy::too_many_arguments)]
    pub fn update_versus(
        &mut self,
        now: f64,
        audio_t: i32,
        first_end: i32,
        in_break: bool,
        over: bool,
        tag_text: Option<String>,
        h: f32,
    ) {
        // the team displays roll toward their values (`ScoreDisplay.Update`): score by 0.75, accuracy by 0.5 per 60 Hz frame
        let frames = (now - self.last_now).max(0.0) / (1000.0 / 60.0);
        let accuracy = self.vs.as_ref().is_some_and(|v| v.opts.scoring == 1);
        if let (Some(t), true) = (&mut self.team, frames > 0.0) {
            for i in 0..2 {
                if t.shown[i] == t.current[i] {
                    continue;
                }
                if accuracy {
                    t.shown[i] = if (t.shown[i] - t.current[i]).abs() < 0.005 {
                        t.current[i]
                    } else {
                        t.current[i] + (t.shown[i] - t.current[i]) * 0.5f64.powf(frames)
                    };
                    t.text[i] = format!("{:05.2}%", t.shown[i]);
                } else {
                    t.shown[i] = if (t.shown[i] - t.current[i]).abs() < 0.5 {
                        t.current[i]
                    } else {
                        t.current[i] + (t.shown[i] - t.current[i]) * 0.75f64.powf(frames)
                    };
                    t.text[i] = format!("{:08}", t.shown[i].round() as i64);
                }
            }
        }
        self.tick_acc += (now - self.last_now).max(0.0);
        self.last_now = now;
        let hide = over || (!in_break && !self.always_visible);
        while self.tick_acc >= 1000.0 / 60.0 {
            self.tick_acc -= 1000.0 / 60.0;
            self.alpha = if hide {
                (self.alpha - 0.04).max(0.0)
            } else {
                (self.alpha + 0.04).min(1.0)
            };
        }
        let Some(vs) = &mut self.vs else { return };
        if !vs.pending || now - vs.last < 1000.0 {
            return;
        }
        if audio_t - first_end < 10000 {
            vs.text = "...".into();
            return;
        }
        vs.last = now;
        let moved = self.reorder(now, h);
        let place = self.vs_place();
        let team = self.team.is_some().then(|| {
            if self.team_winner() == 1 {
                "Blue"
            } else {
                "Red"
            }
        });
        let vs = self.vs.as_mut().unwrap();
        if moved || vs.text == "..." {
            // (a tag match names the playing player, team VS the team in front, else the own place)
            vs.text = tag_text
                .or_else(|| team.map(Into::into))
                .unwrap_or_else(|| format!("#{place}"));
        }
        vs.pending = false;
    }

    /// A lazer skin layout's leaderboard box (its first one in `ruleset`'s section) sets the board's size: as many rows as fit its height
    /// at lazer's row pitch, each as wide as the box (less lazer's inset) unless the item collapses during gameplay (lazer then shows
    /// narrow rows while playing: stable's width stands for them). Without one: stable's 6 rows, 90 wide.
    pub fn fit_layout(
        &mut self,
        layout: Option<&crate::extras::hud_layout::Layout>,
        ruleset: &str,
        now: f64,
        h: f32,
    ) {
        use crate::extras::hud_layout::{self as hl, Kind, Place};
        let item = hl::places(layout, ruleset, Kind::Leaderboard)
            .into_iter()
            .find_map(|p| match p {
                Place::At(i) => Some(i),
                Place::Native => None,
            });
        let (rows, width) = item.map_or((SHOWN, WIDTH), |i| {
            let (w, hh) = (
                i.size.0.unwrap_or(LAZER_BOX.0),
                i.size.1.unwrap_or(LAZER_BOX.1),
            );
            let width = if i.collapse {
                WIDTH
            } else {
                ((w - LAZER_INSET) * SPACING / LAZER_ROW).max(WIDTH * 0.5)
            };
            (((hh + 2.5) / LAZER_ROW).floor().max(1.0) as usize, width)
        });
        if (rows, width) == (self.rows, self.width) {
            return;
        }
        (self.rows, self.width) = (rows, width);
        // names are cut again for the new width
        for e in &mut self.entries {
            (e.label, e.name_fixed) = (e.name.clone(), false)
        }
        self.reposition(now, h);
    }

    /// `ShowStatus`: a bold 12 pt line above the board, fading out over 6 s.
    pub fn show_status(&mut self, s: String, now: f64) {
        self.status = Some((s, now))
    }

    /// ToggleScoreboard: flips AlwaysVisible; in a break the new state is announced (`shown` / `hidden` texts).
    pub fn toggle(&mut self, in_break: bool, shown: String, hidden: String, now: f64) {
        self.always_visible = !self.always_visible;
        if in_break {
            self.show_status(if self.always_visible { shown } else { hidden }, now)
        }
    }

    /// One frame (`Player.UpdateScoreboard`): the layer fades ±0.08 per 60 Hz tick (out once the play is over, or outside breaks unless
    /// always visible); a changed score updates the live row and re-sorts. `h`: window height (for the name cut).
    pub fn update(
        &mut self,
        now: f64,
        score: i32,
        max_combo: i32,
        in_break: bool,
        over: bool,
        h: f32,
    ) {
        self.tick_acc += (now - self.last_now).max(0.0);
        self.last_now = now;
        let hide = over || (!in_break && !self.always_visible);
        while self.tick_acc >= 1000.0 / 60.0 {
            self.tick_acc -= 1000.0 / 60.0;
            self.alpha = if hide {
                (self.alpha - 0.08).max(0.0)
            } else {
                (self.alpha + 0.08).min(1.0)
            };
        }
        let me = self.entries.iter_mut().find(|e| e.tracking).unwrap();
        if me.score != score {
            (me.score, me.combo) = (score, max_combo);
            self.reorder(now, h);
        }
    }

    /// A multiplayer row's new score (stable's `HandleUpdate` from the player's score frame): re-sorted when it changed.
    pub fn set_row(&mut self, name: &str, score: i32, max_combo: i32, now: f64, h: f32) {
        let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| !e.tracking && e.name == name)
        else {
            return;
        };
        if e.score == score {
            return;
        }
        (e.score, e.combo) = (score, max_combo);
        self.reorder(now, h);
    }

    /// `Reorder`: sort (score down, then name, then creation; a match's rows: team, passing first, the win condition), a burst + white
    /// flash when the player moved up, then `Reposition`. True when the player's place changed.
    fn reorder(&mut self, now: f64, h: f32) -> bool {
        // (a tag board keeps its order)
        if self.vs.as_ref().is_some_and(|v| v.tag.is_some()) {
            return false;
        }
        let scoring = self.vs.as_ref().map(|v| v.opts.scoring);
        self.entries.sort_by(|a, b| {
            let by_win = match (&a.vs, &b.vs) {
                (Some(va), Some(vb)) => va
                    .team
                    .cmp(&vb.team)
                    .then(vb.passing.cmp(&va.passing))
                    .then_with(|| match (&va.frame, &vb.frame, scoring) {
                        (Some(_), Some(_), Some(1)) => vb
                            .acc
                            .partial_cmp(&va.acc)
                            .unwrap_or(std::cmp::Ordering::Equal),
                        (Some(fa), Some(fb), Some(2)) => fb.combo.cmp(&fa.combo),
                        _ => b.score.cmp(&a.score),
                    }),
                _ => b.score.cmp(&a.score),
            };
            by_win
                .then_with(|| crate::select::cmp_text(&a.name, &b.name))
                .then(a.order.cmp(&b.order))
        });
        let pos = self.entries.iter().position(|e| e.tracking).unwrap();
        if pos < self.last_tracking_pos {
            let me = &mut self.entries[pos];
            let c = me.colour.to;
            me.colour = Tween {
                from: [255.0; 4],
                to: c,
                t0: now,
                ms: 200.0,
                out: false,
            };
            let p = me.pos.at(now);
            let right = me.vs.as_ref().is_some_and(|v| v.team == 2);
            self.bursts.push((now, (p.0, p.1 + 15.0), right));
        }
        let moved = pos != self.last_tracking_pos;
        self.last_tracking_pos = pos;
        self.reposition(now, h);
        moved
    }

    /// `Reposition`: the leader in the first slot, then the rows from 5 above the player (the top 6 when it is near the top), 36 apart
    /// from the board's corner; rows moving in or out fade over 600 ms, all slide over 600 ms (ease out); rank text = place (none past
    /// the known list in online rankings).
    fn reposition(&mut self, now: f64, h: f32) {
        if self.vs.is_some() {
            return self.reposition_vs(now, h);
        }
        let me = self.entries.iter().position(|e| e.tracking).unwrap();
        // the places that are known: the listed scores when watching a replay, else every row, less a trailing personal best
        let mut known = if self.ranks.replay && !self.ranks.auto {
            self.input_count as i32 - 1
        } else {
            self.entries.len() as i32 - 1
        };
        if !self.ranks.replay && self.entries.last().is_some_and(|e| e.personal_best) {
            known -= 1
        }
        let mut first = me.saturating_sub(self.rows - 1);
        if first > 0 {
            first += 1
        }
        let mut slot = 0;
        let n = self.input_count as f32;
        for i in 0..self.entries.len() {
            let shown = (i >= first && slot < self.rows) || i == 0;
            let e = &mut self.entries[i];
            if shown && !e.tracking && !e.fixed_rank {
                e.target = 0.8 - i as f32 / n * 0.3
            }
            let place = i as i32 + 1;
            if !e.fixed_rank {
                e.rank = if self.ranks.blank_low && place > known {
                    0
                } else {
                    place
                }
            }
            let dest = (self.top_left.0, self.top_left.1 + SPACING * slot as f32);
            if e.visible != shown {
                e.alpha
                    .to(if shown { e.target } else { 0.0 }, now, 600.0, false)
            }
            e.pos.to(dest, now, 600.0, true);
            if shown && !e.name_fixed {
                cut_name(e, self.width, &self.fonts[0], h)
            }
            e.visible = shown;
            if shown {
                slot += 1
            }
        }
    }

    /// A match's `Reposition`: no leader row; red rows count their slots down the right side apart from the rest; places shared by
    /// equal scores; the rank number (the row's index + 1) only changes while the row is passing.
    fn reposition_vs(&mut self, now: f64, h: f32) {
        let me = self.entries.iter().position(|e| e.tracking).unwrap_or(0);
        let first = me.saturating_sub(self.rows - 1);
        let tag = self.vs.as_ref().is_some_and(|v| v.tag.is_some());
        let (mut left, mut right) = (0, 0);
        for i in 0..self.entries.len() {
            let on_right = self.entries[i].vs.as_ref().is_some_and(|v| v.team == 2);
            let slot = if on_right { right } else { left };
            let shown = i >= first && slot < self.rows;
            let e = &mut self.entries[i];
            if e.vs.as_ref().is_some_and(|v| v.passing) {
                e.rank = if tag { 0 } else { i as i32 + 1 }
            }
            let dest = (
                self.top_left.0 + VS_OFFSET,
                self.top_left.1 + SPACING * slot as f32,
            );
            if e.visible != shown {
                e.alpha.to(if shown { 1.0 } else { 0.0 }, now, 600.0, false)
            }
            e.pos.to(dest, now, 600.0, true);
            if shown && !e.name_fixed {
                cut_name(e, self.width, &self.fonts[0], h)
            }
            e.visible = shown;
            if shown {
                if on_right {
                    right += 1
                } else {
                    left += 1
                }
            }
        }
    }

    /// The team overlay: the displays (score font, constant spacing, scale 0.7: blue TopLeft at (0, 120), red TopRight at (W, 120);
    /// accuracy 3 lower in a new-layout skin), the crown (`lobby-crown`, yellow, scale 1.2, centred at (W/2 + offset, 90)) with an additive
    /// copy pulsing 1.2 → 1.3 (ease in) → 1.2 (ease out) every 2 s, then "Blue Team" / "Red Team" (16 pt bold, shadowed) at y 100.
    fn draw_team(&self, cv: &mut Canvas, sp: &Sprites, t: &TeamOverlay, vw: f32, now: f64) {
        let (h, r, la) = (cv.h as f32, cv.h as f32 / 480.0, self.alpha);
        let accuracy = self.vs.as_ref().is_some_and(|v| v.opts.scoring == 1);
        if t.hidden.is_none() {
            let y = if accuracy && sp.new_style() {
                123.0
            } else {
                120.0
            };
            let overlap = sp.ini.overlap("ScoreOverlap") as f32;
            for (i, x) in [(0, 0.0), (1, vw)] {
                let l = text_layout(&sp.font, &t.text[i], true, overlap);
                crate::skinned::hud_text_l(
                    cv,
                    &l,
                    x * r,
                    y * r,
                    r,
                    0.7 * 0.625,
                    i == 1,
                    (255, 255, 255),
                    la,
                );
            }
        }
        let rise = t.hidden.map_or(0.0, |at| {
            20.0 * ease_out(((now - at) / 1000.0).clamp(0.0, 1.0) as f32)
        });
        if let Some(c) = &t.crown {
            let (x, y) = (vw / 2.0 + t.metre.at(now), 90.0 - rise);
            let phase = ((now - t.t0).max(0.0) % 2000.0 / 1000.0) as f32;
            let pulse = if phase < 1.0 {
                1.2 + 0.1 * phase * phase
            } else {
                1.3 - 0.1 * ease_out(phase - 1.0)
            };
            sprite(
                cv,
                c,
                x * r,
                y * r,
                r,
                1.2 * 0.625,
                0.0,
                (255, 255, 0),
                la,
                false,
            );
            sprite(
                cv,
                c,
                x * r,
                y * r,
                r,
                pulse * 0.625,
                0.0,
                (255, 255, 0),
                la,
                true,
            );
        }
        let y = if t.hidden.is_some() { 80.0 } else { 100.0 };
        for (s, x, right) in [("Blue Team", 0.0, false), ("Red Team", vw, true)] {
            if let Some(img) = self.text_img(s, 16.0, true, h) {
                let (iw, ih) = (img.w as f32, img.h as f32);
                let cx = (x * r).round() + if right { -iw / 2.0 } else { iw / 2.0 };
                cv.cmds.push(Cmd::Sprite {
                    img,
                    cx,
                    cy: (y * r).round() + ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: la,
                    additive: false,
                });
            }
        }
    }

    fn text_img(&self, s: &str, size: f32, bold: bool, h: f32) -> Option<Arc<Image>> {
        let px = size * h / 768.0 * 4.0 / 3.0;
        // Aller Light from 20 pt, bold for bold text
        let face = if bold {
            2
        } else if size * h / 768.0 >= 20.0 {
            1
        } else {
            0
        };
        self.text
            .borrow_mut()
            .entry((s.to_string(), (px * 16.0) as u32, bold))
            .or_insert_with(|| {
                let f = self.fonts[face].as_ref().or(self.fonts[0].as_ref())?;
                Some(Arc::new(crate::dialog::shadowed(
                    &crate::select::text_image(f, s, px)?,
                    px * 0.75,
                )))
            })
            .clone()
    }

    /// `draw` where a lazer skin layout puts the board (`DrawableGameplayLeaderboard` in `ruleset`'s section): each copy's box is the item's
    /// Width x Height with stable's board (its left edge at x 0, rows from `top` virtual) at the top-left. Lazer layouts put the board at a
    /// negative x to hide its rounded left edge; stable's text starts at that edge (the row backgrounds reach further left, off screen, like
    /// stable's), so a placed board keeps it on screen.
    pub fn draw_laid_out(&self, cv: &mut Canvas, sp: &Sprites, now: f64, ruleset: &str, top: f32) {
        use crate::extras::hud_layout::{self as hl, Kind, Place};
        let mut layer = Canvas::new(cv.w, cv.h, 0);
        self.draw(&mut layer, sp, now);
        let r = cv.h as f32 / 480.0;
        // one stable row (SPACING virtual) as tall as one of lazer's (`DrawableGameplayLeaderboardScore.PANEL_HEIGHT` 38 + the flow's
        // 2.5 spacing), so the layout's scale gives lazer's size (stable's board is otherwise ~1.42x lazer's)
        let native = hl::Native {
            at: (0.0, top * r),
            k: SPACING * r / LAZER_ROW,
            rot: 0.0,
        };
        for p in hl::places(sp.layout.as_ref(), ruleset, Kind::Leaderboard) {
            let from = cv.cmds.len();
            cv.cmds.extend(layer.cmds.iter().cloned());
            let Place::At(item) = p else { continue };
            let b = hl::Bounds::new(item.size.0.unwrap_or(0.0), item.size.1.unwrap_or(0.0));
            hl::place(cv, from, &[p], native, b);
            let left = hl::map_point(cv, item, native, b, native.at).0;
            if left < 0.0 {
                for c in &mut cv.cmds[from..] {
                    match c {
                        Cmd::Sprite { cx, .. } => *cx -= left,
                        Cmd::Tris { pts, .. } => {
                            for p in pts {
                                p.0 -= left
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// The board's sprites (backgrounds, rank numbers, texts, bursts, the status line), at the layer alpha.
    pub fn draw(&self, cv: &mut Canvas, sp: &Sprites, now: f64) {
        if self.alpha <= 0.0 {
            return;
        }
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let la = self.alpha;
        // a colour's alpha byte scales the sprite alpha when it is 1..254
        let byte = |a: f32| if a > 0.0 && a < 255.0 { a / 255.0 } else { 1.0 };
        // `scoreentry` text (fixed-width digits, 2.5 / 3 overlap) at `mult` from the left (`right`: the right edge) of `x`, top `y`
        let digits = |cv: &mut Canvas,
                      s: &str,
                      x: f32,
                      y: f32,
                      mult: f32,
                      overlap: f32,
                      right: bool,
                      tint: (u8, u8, u8),
                      a: f32| {
            let (glyphs, w) = text_layout(&sp.entry, s, true, overlap);
            let x0 = if right { x - w * 0.625 * mult } else { x };
            for (g, gx) in glyphs {
                let (gw, gh) = (
                    g.img.w as f32 / g.scale as f32 * 0.625 * mult,
                    g.img.h as f32 / g.scale as f32 * 0.625 * mult,
                );
                sprite(
                    cv,
                    g,
                    (x0 + gx * 0.625 * mult + gw / 2.0) * r,
                    (y + gh / 2.0) * r,
                    r,
                    0.625 * mult,
                    0.0,
                    tint,
                    a,
                    false,
                );
            }
        };
        let vw = crate::width_scaled(cv.w as f32 / r);
        // a red match row sits on the right (its field mirrors x, its texts align the other way)
        let right = |e: &Entry| e.vs.as_ref().is_some_and(|v| v.team == 2);
        let mx = |e: &Entry, x: f32| if right(e) { vw - x } else { x };
        // a match's "#n": 60 pt (no shadow) BottomRight at 5, 4 from the bottom-right corner, alpha 100, under the rows
        if let Some(vs) = &self.vs {
            let a = la * 100.0 / 255.0
                * vs.text_gone
                    .map_or(1.0, |t| (1.0 - (now - t) as f32 / 100.0).max(0.0));
            let face = self.fonts[1].as_ref().or(self.fonts[0].as_ref());
            if let Some(img) = face
                .filter(|_| a > 0.0 && !vs.text.is_empty())
                .and_then(|f| crate::select::text_image(f, &vs.text, 60.0 * h / 768.0 * 4.0 / 3.0))
            {
                let (iw, ih) = (img.w as f32, img.h as f32);
                cv.cmds.push(Cmd::Sprite {
                    img: Arc::new(img),
                    cx: ((vw - 5.0) * r).round() - iw / 2.0,
                    cy: ((480.0 - 4.0) * r).round() - ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: a,
                    additive: false,
                });
            }
        }
        // backgrounds (`menu-button-background`, origin (470, 20) (right: (230, 20)), scale 0.62), then the rank numbers, then the texts
        for e in &self.entries {
            let a = e.alpha.at(now) * la;
            let (Some(bg), true) = (&self.bg, a > 0.0) else {
                continue;
            };
            let p = e.pos.at(now);
            let c = e.colour.at(now);
            let k = 0.62 * 0.625;
            let (bw, bh) = (
                bg.img.w as f32 / bg.scale as f32 * k,
                bg.img.h as f32 / bg.scale as f32 * k,
            );
            // (the results screen's: origin (26, 20))
            // (a field that mirrors x keeps the origin unmirrored)
            let ox = if self.results {
                26.0
            } else if right(e) {
                230.0
            } else {
                470.0
            };
            let (x0, y0) = (
                if right(e) {
                    vw - p.0 - ox * k
                } else {
                    p.0 - ox * k
                },
                p.1 - 20.0 * k,
            );
            let n = cv.cmds.len();
            sprite(
                cv,
                bg,
                (x0 + bw / 2.0) * r,
                (y0 + bh / 2.0) * r,
                r,
                k,
                0.0,
                (c[0] as u8, c[1] as u8, c[2] as u8),
                a * byte(c[3]),
                false,
            );
            // a wider row (lazer layout) stretches the background to its right by the extra width
            let extra = (self.width - WIDTH) * r;
            if let Some(Cmd::Sprite { cx, w, .. }) = cv.cmds.get_mut(n).filter(|_| extra != 0.0) {
                *w += extra;
                *cx += extra / 2.0
            }
        }
        for e in &self.entries {
            let a = e.alpha.at(now) * la;
            if a <= 0.0 || e.rank <= 0 {
                continue;
            }
            let p = e.pos.at(now);
            digits(
                cv,
                &e.rank.to_string(),
                mx(e, p.0 + self.width - 8.0),
                p.1 - 2.0,
                2.2,
                3.0,
                !right(e),
                (255, 255, 255),
                a * 80.0 / 255.0,
            );
        }
        let scoring = self.vs.as_ref().map_or(0, |v| v.opts.scoring);
        for e in &self.entries {
            let a = e.alpha.at(now) * la;
            if a <= 0.0 {
                continue;
            }
            let p = e.pos.at(now);
            if let Some(img) = self.text_img(&e.label, 14.0, false, h) {
                let (iw, ih) = (img.w as f32, img.h as f32);
                let x = (mx(e, p.0) * r).round() + if right(e) { -iw / 2.0 } else { iw / 2.0 };
                let tint = e.vs.as_ref().map_or([1.0; 3], |v| {
                    let c = v.name_colour.at(now);
                    [c[0] / 255.0, c[1] / 255.0, c[2] / 255.0]
                });
                cv.cmds.push(Cmd::Sprite {
                    img,
                    cx: x,
                    cy: ((p.1 - 2.0) * r).round() + ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint,
                    alpha: a,
                    additive: false,
                });
            }
            // (a match's accuracy win condition shows the accuracy, its combo one swaps the two)
            let combo = format!("{}{}", grouped(e.combo), if e.combo > 0 { "x" } else { "" });
            let total = if e.score > 0 {
                grouped(e.score)
            } else {
                "-".into()
            };
            let (score, combo) = match (scoring, &e.vs) {
                (1, Some(v)) => (
                    if e.score > 0 {
                        format!("{}%", two_places(v.acc as f64 * 100.0))
                    } else {
                        "-".into()
                    },
                    combo,
                ),
                (2, Some(_)) => (combo, total),
                _ => (total, combo),
            };
            digits(
                cv,
                &score,
                mx(e, p.0 + 2.0),
                p.1 + 18.0,
                1.0,
                2.5,
                right(e),
                (255, 255, 255),
                a,
            );
            digits(
                cv,
                &combo,
                mx(e, p.0 + self.width - 8.0),
                p.1 + 18.0,
                1.0,
                2.5,
                !right(e),
                (153, 251, 255),
                a,
            );
        }
        // a match row's avatar (fit in 51 texels, centred at (−15.6, 12.51)), skip mark (`multi-skipped`, BottomRight at (86, 30)) and hit icons
        if let Some(vs) = &self.vs {
            for e in &self.entries {
                let (Some(v), a) = (&e.vs, e.alpha.at(now) * la) else {
                    continue;
                };
                let p = e.pos.at(now);
                if let (Some(img), true) = (&v.avatar, a > 0.0) {
                    let k = 51.0 * 0.625 / img.w.max(img.h).max(1) as f32 * r;
                    cv.cmds.push(Cmd::Sprite {
                        img: img.clone(),
                        cx: mx(e, p.0 - 15.6) * r,
                        cy: (p.1 + 12.51) * r,
                        w: img.w as f32 * k,
                        h: img.h as f32 * k,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0; 3],
                        alpha: a,
                        additive: false,
                    });
                }
                if let (Some(sp), Some((t0, gone))) = (&vs.skip, v.skip) {
                    let sa = ((now - t0) / 100.0).clamp(0.0, 1.0) as f32
                        * gone.map_or(1.0, |g| (1.0 - (now - g) as f32 / 100.0).max(0.0))
                        * a;
                    let (w, hh) = (
                        sp.img.w as f32 / sp.scale as f32 * 0.625,
                        sp.img.h as f32 / sp.scale as f32 * 0.625,
                    );
                    let x = mx(e, p.0 + 86.0);
                    sprite(
                        cv,
                        sp,
                        (if right(e) { x + w / 2.0 } else { x - w / 2.0 }) * r,
                        (p.1 + 30.0 - hh / 2.0) * r,
                        r,
                        0.625,
                        0.0,
                        (255, 255, 255),
                        sa,
                        false,
                    );
                }
            }
            let live = self.entries.iter().filter_map(|e| {
                e.vs.as_ref()
                    .and_then(|v| v.hit.as_ref())
                    .map(|hit| (hit, mx(e, e.pos.at(now).0 - 15.6), e.pos.at(now).1 + 12.51))
            });
            let old = vs.old_hits.iter().filter_map(|hit| {
                hit.left
                    .map(|((x, y), _)| (hit, if hit.right { vw - x } else { x }, y))
            });
            for (hit, x, y) in old.chain(live) {
                let Some(sp) = vs.hits.get(&hit.name) else {
                    continue;
                };
                let (a, sc) = hit_look(hit, now);
                sprite(
                    cv,
                    sp,
                    x * r,
                    y * r,
                    r,
                    0.625 * sc,
                    0.0,
                    (255, 255, 255),
                    a * la,
                    false,
                );
            }
        }
        // moved up: `scoreboard-explosion-2` (CentreLeft, additive) stretching 1 → 6 wide and 1.2 high over 200 ms (ease out), fading over
        // 400; `-1` growing to 1.3 high over 700 ms, fading over 700 (a right-aligned row's: CentreRight, flipped)
        for &(t0, (x, y), flip) in &self.bursts {
            let dt = (now - t0) as f32;
            for (i, (fade, grow, sx, sy)) in [(400.0, 200.0, 6.0, 1.2), (700.0, 700.0, 1.0, 1.3)]
                .into_iter()
                .enumerate()
                .rev()
            {
                let Some(s) = &self.explosion[1 - i] else {
                    continue;
                };
                let a = (1.0 - dt / fade).max(0.0) * la;
                if a <= 0.0 {
                    continue;
                }
                let k = ease_out(dt / grow);
                let (vx, vy) = (1.0 + (sx - 1.0) * k, 1.0 + (sy - 1.0) * k);
                let (w, hh) = (
                    s.img.w as f32 / s.scale as f32 * 0.625 * vx * r,
                    s.img.h as f32 / s.scale as f32 * 0.625 * vy * r,
                );
                let cx = if flip {
                    (vw - x) * r - w / 2.0
                } else {
                    x * r + w / 2.0
                };
                cv.cmds.push(Cmd::Sprite {
                    img: s.img.clone(),
                    cx,
                    cy: y * r,
                    w,
                    h: hh,
                    ang: 0.0,
                    uv: if flip {
                        [1.0, 0.0, 0.0, 1.0]
                    } else {
                        [0.0, 0.0, 1.0, 1.0]
                    },
                    tint: [1.0; 3],
                    alpha: a,
                    additive: true,
                });
            }
        }
        if let Some(t) = &self.team {
            self.draw_team(cv, sp, t, vw, now)
        }
        // the tag arrow (yellow-green), swinging 170 → 150 (ease in) and back (ease out) every 600 ms
        if let Some((t, Some(sp))) = self
            .vs
            .as_ref()
            .and_then(|v| v.tag.as_ref())
            .filter(|_| !self.results)
            .map(|t| (t, t.arrow.as_ref()))
        {
            let a = t.alpha.at(now) * la;
            let p = ((now - t.t0).max(0.0) % 600.0) as f32;
            let x = self.top_left.0
                + if p < 300.0 {
                    170.0 - 20.0 * (p / 300.0).powi(2)
                } else {
                    150.0 + 20.0 * ease_out((p - 300.0) / 300.0)
                };
            let x = if t.red { vw - x } else { x };
            let n = cv.cmds.len();
            if a > 0.0 {
                sprite(
                    cv,
                    sp,
                    x * r,
                    t.y.at(now) * r,
                    r,
                    0.625 * 0.5,
                    0.0,
                    (154, 205, 50),
                    a,
                    false,
                )
            }
            if let (false, Some(Cmd::Sprite { uv, .. })) = (t.red, cv.cmds.get_mut(n)) {
                *uv = [uv[2], uv[1], uv[0], uv[3]]
            }
        }
        if let Some((s, t0)) = &self.status {
            let a = (1.0 - (now - t0) as f32 / 6000.0).max(0.0) * la;
            if let Some(img) = self.text_img(s, 12.0, true, h).filter(|_| a > 0.0) {
                let (iw, ih) = (img.w as f32, img.h as f32);
                let (x, y) = (self.top_left.0, self.top_left.1 - 5.0);
                cv.cmds.push(Cmd::Sprite {
                    img,
                    cx: (x * r).round() + iw / 2.0,
                    cy: (y * r).round() - ih / 2.0,
                    w: iw,
                    h: ih,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn board(scores: &[i32]) -> Scoreboard {
        let saved = scores
            .iter()
            .enumerate()
            .map(|(i, &s)| Saved {
                name: format!("p{i}"),
                score: s,
                max_combo: 10,
                rank: i as i32 + 1,
                ..Default::default()
            })
            .collect();
        Scoreboard::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: false,
            },
            &[],
            "me",
            saved,
            Ranks::default(),
            (0.0, 205.0),
            true,
            None,
            0.0,
            480.0,
        )
        .unwrap()
    }

    /// Online (Top): the personal best keeps its own rank and full alpha; the player below the known list gets no number.
    #[test]
    fn online_ranks() {
        let mut saved: Vec<Saved> = [900, 800, 700]
            .iter()
            .enumerate()
            .map(|(i, &s)| Saved {
                name: format!("p{i}"),
                score: s,
                rank: i as i32 + 1,
                ..Default::default()
            })
            .collect();
        saved.push(Saved {
            name: "me".into(),
            score: 100,
            rank: 4321,
            fixed_rank: true,
            personal_best: true,
            colour: Some([255.0, 69.0, 0.0, 150.0]),
            ..Default::default()
        });
        let ranks = Ranks {
            blank_low: true,
            ..Default::default()
        };
        let mut b = Scoreboard::new(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: false,
            },
            &[],
            "me",
            saved,
            ranks,
            (0.0, 205.0),
            true,
            None,
            0.0,
            480.0,
        )
        .unwrap();
        let rank =
            |b: &Scoreboard, f: fn(&Entry) -> bool| b.entries.iter().find(|e| f(e)).unwrap().rank;
        // rows: p0 p1 p2 pb(100) me(0): known places = 5 − 1 − 1 (trailing personal best) = 3
        assert_eq!(
            (
                rank(&b, |e| e.personal_best),
                rank(&b, |e| e.tracking),
                b.input_count
            ),
            (4321, 0, 3)
        );
        assert_eq!(
            b.entries.iter().find(|e| e.personal_best).unwrap().target,
            1.0
        );
        // passing p2: 3rd, within the known places
        b.update(16.7, 750, 5, false, false, 480.0);
        assert_eq!(rank(&b, |e| e.tracking), 3);
        // with a local / friends ranking every place is numbered
        let mut l = board(&[900]);
        l.update(16.7, 1, 1, false, false, 480.0);
        assert_eq!(rank(&l, |e| e.tracking), 2);
    }

    #[test]
    fn match_board_sorts_by_passing_and_waits_before_ranking() {
        let rows = (0..3)
            .map(|i| VsRow {
                slot: i,
                name: format!("p{i}"),
                team: 0,
                mods: 0,
            })
            .collect();
        let mut b = Scoreboard::versus(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: false,
            },
            &[],
            rows,
            1,
            3,
            VsOpts {
                scoring: 0,
                mode: 0,
                team: false,
            },
            (0.0, 150.0),
            true,
            0.0,
            480.0,
        )
        .unwrap();
        let f = |score: i32, pass: bool| osm_db::ScoreFrame {
            score,
            pass,
            hp: 200,
            n300: 1,
            combo: 1,
            ..Default::default()
        };
        b.vs_frame(0, &f(500, true), 0.0);
        b.vs_frame(1, &f(300, true), 0.0);
        b.vs_frame(2, &f(900, false), 0.0);
        // before 10 s past the first object: "..." and no re-sort
        b.update_versus(16.7, 5000, 1000, false, false, None, 480.0);
        assert_eq!(b.vs.as_ref().unwrap().text, "...");
        b.update_versus(2000.0, 12000, 1000, false, false, None, 480.0);
        let order: Vec<_> = b.entries.iter().map(|e| e.name.clone()).collect();
        // the failed player sorts last despite the best score
        assert_eq!(order, ["p0", "p1", "p2"]);
        assert_eq!(b.vs.as_ref().unwrap().text, "#2");
        // a not-passing row is grey, a passing one by HP (200: (0, 20, 200))
        assert_eq!(b.entries[2].colour.to[..3], [80.0, 80.0, 80.0]);
        assert_eq!(b.entries[0].colour.to[..3], [0.0, 20.0, 200.0]);
        // ties share a place
        b.vs_frame(1, &f(500, true), 2100.0);
        b.update_versus(3200.0, 13000, 1000, false, false, None, 480.0);
        assert_eq!(b.vs_place(), 1);
    }

    #[test]
    fn team_overlay_follows_the_team_in_front() {
        let rows = [(0, 1), (1, 1), (2, 2)]
            .into_iter()
            .map(|(i, team)| VsRow {
                slot: i,
                name: format!("p{i}"),
                team,
                mods: 0,
            })
            .collect();
        let mut b = Scoreboard::versus(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &[],
                hires: false,
            },
            &[],
            rows,
            0,
            3,
            VsOpts {
                scoring: 0,
                mode: 0,
                team: true,
            },
            (0.0, 150.0),
            true,
            0.0,
            480.0,
        )
        .unwrap();
        let f = |score: i32, pass: bool| osm_db::ScoreFrame {
            score,
            pass,
            hp: 200,
            n300: 1,
            combo: 1,
            ..Default::default()
        };
        b.vs_frame(0, &f(300, true), 0.0);
        b.vs_frame(1, &f(300, true), 0.0);
        b.vs_frame(2, &f(500, true), 0.0);
        // blue 600 vs red 500: blue in front, the crown 20 left; the text names the team at once
        assert_eq!(b.team_winner(), 1);
        assert!((b.team.as_ref().unwrap().metre.to + 20.0).abs() < 1e-3);
        assert_eq!(b.vs.as_ref().unwrap().text, "Blue");
        // a row not passing counts for nothing: red in front
        b.vs_frame(1, &f(300, false), 10.0);
        assert_eq!(b.team_winner(), 2);
        assert_eq!(b.vs.as_ref().unwrap().text, "Red");
        assert!(!b.team_failed(1) && !b.team_failed(2));
        b.vs_failed(0, 20.0);
        assert!(b.team_failed(1));
        // the displays roll toward the totals
        b.update_versus(1000.0, 0, 0, false, false, None, 480.0);
        assert_eq!(b.team.as_ref().unwrap().text[1], "00000500");
    }

    #[test]
    fn tag_board_keeps_its_order_and_marks_the_playing_row() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: false,
        };
        let rows = (0..3)
            .map(|i| VsRow {
                slot: i,
                name: format!("p{i}"),
                team: 0,
                mods: 0,
            })
            .collect();
        let mut b = Scoreboard::versus(
            &skin,
            &[],
            rows,
            1,
            3,
            VsOpts {
                scoring: 0,
                mode: 0,
                team: false,
            },
            (0.0, 150.0),
            true,
            0.0,
            480.0,
        )
        .unwrap();
        b.into_tag(&skin, false, 0.0, 480.0);
        let f = |score: i32| osm_db::ScoreFrame {
            score,
            pass: true,
            hp: 200,
            n300: 1,
            combo: 1,
            ..Default::default()
        };
        b.vs_frame(2, &f(900), 0.0);
        // (within 10 s of the first object's end the text waits as "...", then names the playing player)
        b.update_versus(5000.0, 5000, 0, false, false, Some("p2".into()), 480.0);
        b.update_versus(20000.0, 20000, 0, false, false, Some("p2".into()), 480.0);
        assert_eq!(
            b.vs_order().iter().map(|o| o.0).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(b.entries.iter().all(|e| e.rank == 0));
        assert_eq!(b.vs.as_ref().unwrap().text, "p2");
        b.tag_active(Some(2), 100.0);
        assert_eq!(b.entries[2].colour.at(1000.0), TAG_ACTIVE);
        assert_eq!(b.entries[0].colour.at(1000.0), TAG_INACTIVE);
    }

    #[test]
    fn grouping() {
        assert_eq!(
            (grouped(0), grouped(999), grouped(1000), grouped(1234567)),
            (
                String::new(),
                "999".into(),
                "1,000".into(),
                "1,234,567".into()
            )
        )
    }

    #[test]
    fn rows_follow_the_player_and_the_leader_stays() {
        let mut b = board(&[900, 800, 700, 600, 500, 400, 300, 200]);
        // at 0 the player is last (9th): the leader + rows 5..8 + the player
        let shown: Vec<_> = b
            .entries
            .iter()
            .filter(|e| e.visible)
            .map(|e| e.name.clone())
            .collect();
        assert_eq!(shown, ["p0", "p4", "p5", "p6", "p7", "me"]);
        b.update(16.7, 650, 5, false, false, 480.0);
        let me = b.entries.iter().position(|e| e.tracking).unwrap();
        assert_eq!((me, b.entries[me].rank), (3, 4));
        // moving up made a burst
        assert_eq!(b.bursts.len(), 1);
        let shown: Vec<_> = b
            .entries
            .iter()
            .filter(|e| e.visible)
            .map(|e| e.name.clone())
            .collect();
        assert_eq!(shown, ["p0", "p1", "p2", "me", "p3", "p4"]);
    }

    #[test]
    fn layer_fades_with_visibility_and_breaks() {
        let mut b = board(&[100]);
        b.always_visible = false;
        for k in 1..=30 {
            b.update(k as f64 * 1000.0 / 60.0, 0, 0, false, false, 480.0)
        }
        assert_eq!(b.alpha, 0.0);
        for k in 31..=60 {
            b.update(k as f64 * 1000.0 / 60.0, 0, 0, true, false, 480.0)
        }
        assert_eq!(b.alpha, 1.0);
    }
}
