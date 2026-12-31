//! What stable adds to play while watching (a replay or Auto) and with unrankable mods.
//! Drawn where stable's DrawOverlay is: above the scoreboard, under the HUD (score, combo, HP bar, mod icons, progress) and the key overlay.
//! - Marquee (replay mode only): "REPLAY MODE - Watching <player> play <Artist - Title [Version]>", text 13 white with its shadow, field 6
//!   (x from the left), TopLeft at y 60, moving from the right edge (x = virtual width) to −text width over text width × 52 ms, linear,
//!   looping; fades in over 4000 ms. Both start when the player is created. Not drawn with Cinema or after H.
//! - `play-unranked` (the mods can't rank): field 7 (top centre) at (0, 45), Centre, fades in over 2000 ms
//!   from the player's creation, in the HUD layer (its alpha; gone with Cinema).
//!   Both draw from the load on (stable draws the player only once its skip is set up).
//! - Buttons (replay mode only), built-in textures, field 8 (from the right), Centre at x 40, y 85 + 20 per button: `overlay-collections`,
//!   `overlay-discussion` (logged in on a map with an online id), `overlay-1x` (speed), `overlay-endreplay`; FadeInFromZero 500 from the
//!   player's creation; hover tints White → (255,247,197) over 100 ms from the current colour (back the same way); a left or right press
//!   over one clicks it. Played with mods (the load completes), all move down 55 over 500 ms (quad out). Not drawn / clickable with
//!   Cinema or after H.
//! - osmium's own (not in stable): an Export button under End Replay (`overlay-endreplay`'s look, a video camera icon and "Export"), which
//!   renders the watched replay to a video file; grey and not clickable while a video export runs.
//! - Discussion: toggles the comment box (every part fades in / out over 100 ms from where it is; the button shows
//!   `overlay-discussion2` while it is open). Built-in `commentbox`, TopRight at 70 from the right, 24 above the button: its top 52
//!   texture rows, one middle row stretched to the text's extra lines, then the rest. Inside: a pTextBox 12 (bold) 6 right of the box's
//!   left edge, 23 down, the box's width − 24 wide, wrapping, at most 80 characters, unfocused background (51,197,234,150), placeholder
//!   "Click to add a comment at the current time!"; pCheckboxes 0.7 "Difficulty" / "Song" / "Player" (online replays only) at 250 /
//!   170 / 90 left of the box's right edge, 5 down, picking the comment's target (one at a time); "Show Comments" (cfg
//!   ShowReplayComments) at 250 left, 37.5 down; supporters get a 20 × 20 texel colour swatch at +(124, 1) from it and "Colour" (10.5) at
//!   +(94, 2) (a click opens the system colour picker, refused in fullscreen).
//! - Focusing the box (a click, released) empties the placeholder and pauses (the comment's time is the song time then); Enter
//!   commits (key-confirm): without a target "Select a target for your comment first!" (centre, 1500 ms) and the box keeps the
//!   focus; else the comment is posted ("Sending...", the box disabled until 5000 song ms after the focus; "Please wait before commenting
//!   again..." once answered, with "Your comment has been submitted!" (Orange, 3000)). Esc or a click elsewhere drops the focus without
//!   posting. Any commit unpauses.
//! - Comments (fetched once, when shown): each line "time\ttarget\tformat\ttext", target map / song / replay. On the song clock
//!   from its time, 14 bold with a shadow, top-centred: scrolling from right of the screen to left of it over 4000 + min(5000, 60 × length)
//!   ms, map / song comments in rows from y 80 down, replay comments from 420 up (a row set restarts when the last one ended, or past
//!   300 / above 300). "player" (green (33,246,22), 18, at (centre, 440)) and "creator" ((51,224,255), 18, (centre, 40)) pop instead:
//!   fade in 200 ms, scale 1.8 → 1 (quad out), shown for 3000..5000 ms + 100. "bat": OrangeRed 20, "subscriber": (255,223,46) 17; a
//!   second "|RRGGBB" field sets the colour. The checkboxes then count each target ("Difficulty (n)").
use crate::collections::text_cursor;
use crate::draw::{Canvas, Cmd};
use crate::skinned::{ease_out, Sp};
use crate::text_edit::{Edit, Key, TextEdit};
use crate::widgets::{put, Checkbox, Texts};
use osm_assets::{Image, Resources, SkinLookup};
use std::sync::Arc;

/// A replay-mode button.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Collections,
    Discussion,
    Speed,
    End,
    /// osmium's own: render the watched replay to a video file
    Export,
}

/// Replay speed (stable's FF cycle): normal → fast (× 1.5) → half (÷ 1.5) → normal.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Speed {
    #[default]
    Normal,
    Fast,
    Half,
}

impl Speed {
    pub fn next(self) -> Self {
        match self {
            Self::Normal => Self::Fast,
            Self::Fast => Self::Half,
            Self::Half => Self::Normal,
        }
    }
    /// The playback rate's factor on top of the mods' own.
    pub fn factor(self) -> f64 {
        match self {
            Self::Normal => 1.0,
            Self::Fast => 1.5,
            Self::Half => 1.0 / 1.5,
        }
    }
    fn texture(self) -> &'static str {
        match self {
            Self::Normal => "overlay-1x",
            Self::Fast => "overlay-2x",
            Self::Half => "overlay-half",
        }
    }
}

struct OverlayButton {
    kind: Button,
    img: Option<Sp>,
    hovered: bool,
    /// hover tint: from, to, since
    tint: ([f32; 3], [f32; 3], f64),
}

/// What a comment is about.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Map,
    Song,
    Replay,
}

impl Target {
    /// The name the comment server uses.
    pub fn name(self) -> &'static str {
        match self {
            Self::Map => "map",
            Self::Song => "song",
            Self::Replay => "replay",
        }
    }
}

/// One comment from the server.
#[derive(Clone, PartialEq, Debug)]
pub struct Comment {
    pub time: i32,
    pub target: Target,
    pub format: String,
    pub text: String,
}

impl Comment {
    /// How long it shows (ms).
    pub fn display_ms(&self) -> i32 {
        4000 + (self.text.chars().count() as i32 * 60).min(5000)
    }
}

/// The comment server's answer: one comment per line, "time\ttarget\tformat\ttext" (time 0 and unknown targets dropped), by time.
pub fn parse_comments(body: &str) -> Vec<Comment> {
    let mut out: Vec<Comment> = body
        .split('\n')
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 4 {
                return None;
            }
            let time: i32 = f[0].trim().parse().ok().filter(|&t| t != 0)?;
            let target = match f[1].trim().to_ascii_lowercase().as_str() {
                "map" => Target::Map,
                "song" => Target::Song,
                "replay" => Target::Replay,
                _ => return None,
            };
            Some(Comment {
                time,
                target,
                format: f[2].to_string(),
                text: f[3].to_string(),
            })
        })
        .collect();
    out.sort_by_key(|c| c.time);
    out
}

/// "RRGGBB" → colour (anything else: white).
fn hex_colour(s: &str) -> [u8; 3] {
    let b = |i: usize| s.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok());
    match (s.len(), b(0), b(2), b(4)) {
        (6, Some(r), Some(g), Some(b)) => [r, g, b],
        _ => [255; 3],
    }
}

/// A comment on screen: text, size, colour, song-time span, and either a scroll (from x, to x, y) or a pop (x, y).
struct Shown {
    text: String,
    size: f32,
    colour: [u8; 3],
    from: i32,
    to: i32,
    scroll: Option<(f32, f32)>,
    x: f32,
    y: f32,
}

const PLACEHOLDER: &str = "Click to add a comment at the current time!";
const BOX_TEXT_LIMIT: usize = 80;
/// the colour swatch: a white pixel scaled 20 times (texels are 0.625 units)
const SWATCH: f32 = 20.0 * 0.625;

/// A request for the game to carry out.
#[derive(Clone, PartialEq, Debug)]
pub enum Event {
    Clicked(Button),
    /// pause / unpause the play (the comment box took / lost the focus)
    Pause,
    Unpause,
    /// fetch the comments
    Fetch,
    /// post a comment: target, text, colour ("RRGGBB" unless white), song time
    Post {
        target: Target,
        text: String,
        colour: Option<String>,
        time: i32,
    },
    /// open the system colour picker
    PickColour,
    /// the "Show Comments" option changed
    ShowComments(bool),
    /// a centre message (ms)
    Notice(String, f64),
    Sound(&'static str),
}

/// One frame of input: the mouse in window px (None: taken / off the game), the mouse buttons held, the frame's typing, the song time,
/// whether the play is paused, the window size and Cinema.
pub struct In<'a> {
    pub mouse: Option<(f32, f32)>,
    pub buttons: i32,
    pub edits: &'a [Edit],
    pub song: i32,
    pub paused: bool,
    pub size: (usize, usize),
    pub cinema: bool,
}

/// The discussion button's comment box.
struct CommentBox {
    tex: Option<Sp>,
    texts: Texts,
    boxes: (Option<Sp>, Option<Sp>),
    /// fade: from, to, since
    fade: (f32, f32, f64),
    text: String,
    edit: TextEdit,
    focus: bool,
    focus_at: f64,
    enabled: bool,
    /// the text changed once (stable sizes the box only on a change, so a wrapping first placeholder doesn't grow it)
    sized: bool,
    /// difficulty, song, player
    checks: [Checkbox; 3],
    online: bool,
    show: Checkbox,
    target: Option<Target>,
    counts: [i32; 3],
    supporter: bool,
    colour: Option<[u8; 3]>,
    /// the song time the focus paused the play at
    commit_start: i32,
    requested: bool,
    /// the press waiting for its release: what, where (virtual)
    press: Option<(Press, (f32, f32))>,
    tip: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq)]
enum Press {
    Text,
    Check(usize),
    Show,
}

/// How a comment box opens: the replay is stored online, the user is a supporter, cfg ShowReplayComments.
pub struct CommentSetup {
    pub online: bool,
    pub supporter: bool,
    pub show: bool,
}

pub struct ReplayOverlay {
    marquee: Option<Marquee>,
    unranked: Option<Sp>,
    /// osmium's: the unranked sprite fades out again (`unranked_briefly`)
    brief: bool,
    /// when the overlay was first drawn
    drawn: Option<f64>,
    start: f64,
    hidden: bool,
    buttons: Vec<OverlayButton>,
    textures: std::collections::HashMap<&'static str, Sp>,
    speed: Speed,
    discussion_open: bool,
    exporting: bool,
    /// when the buttons started moving down
    pushed: Option<f64>,
    comment_box: Option<CommentBox>,
    shown: Vec<Shown>,
    prev_buttons: i32,
    /// the window's width in virtual units at the last update
    last_vw: f32,
}

const WHITE: [f32; 3] = [1.0; 3];
const HOVER: [f32; 3] = [1.0, 247.0 / 255.0, 197.0 / 255.0];

fn tint_at((from, to, at): ([f32; 3], [f32; 3], f64), now: f64) -> [f32; 3] {
    let k = ((now - at) / 100.0).clamp(0.0, 1.0) as f32;
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k)
}

/// The marquee's text, rendered for the window height it was made at.
struct Marquee {
    text: String,
    /// Aller, Aller Light
    font: [Option<fontdue::Font>; 2],
    img: Option<(usize, Arc<Image>)>,
}

impl ReplayOverlay {
    /// `watching`: replay mode (`player` is the replay's name, "osu!" for Auto); `title`: the map's display title; `unranked`: the
    /// mods can't rank; `now`: the player's creation (wall ms).
    /// `comments`: the discussion button and its comment box (logged in, the map has an online id). `export`: the Export button.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        skin: &SkinLookup,
        res: &[&Resources],
        watching: Option<&str>,
        title: &str,
        unranked: bool,
        comments: Option<CommentSetup>,
        export: bool,
        now: f64,
    ) -> Self {
        let discussion = comments.is_some() && watching.is_some();
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let marquee = watching.map(|p| Marquee {
            text: format!("REPLAY MODE - Watching {p} play {title}"),
            font: [font("Aller"), font("Aller_Lt")],
            img: None,
        });
        let sp = |f: osm_assets::Found| Sp {
            img: Arc::new(f.img),
            scale: f.scale,
        };
        let unranked = unranked
            .then(|| skin.find("play-unranked"))
            .flatten()
            .map(sp);
        let mut textures = std::collections::HashMap::new();
        let mut buttons = vec![];
        if watching.is_some() {
            for name in [
                "overlay-collections",
                "overlay-discussion",
                "overlay-discussion2",
                "overlay-1x",
                "overlay-2x",
                "overlay-half",
                "overlay-endreplay",
            ] {
                if let Some(f) = skin.find_flags(name, 1) {
                    textures.insert(name, sp(f));
                }
            }
            if let Some(e) = textures
                .get("overlay-endreplay")
                .filter(|_| export)
                .and_then(|b| export_button(b, res))
            {
                textures.insert("overlay-export-off", greyed(&e));
                textures.insert("overlay-export", e);
            }
            let kinds = [
                Button::Collections,
                Button::Discussion,
                Button::Speed,
                Button::End,
                Button::Export,
            ];
            buttons = kinds
                .into_iter()
                .filter(|&k| {
                    (k != Button::Discussion || discussion) && (k != Button::Export || export)
                })
                .map(|kind| OverlayButton {
                    kind,
                    img: None,
                    hovered: false,
                    tint: (WHITE, WHITE, f64::MIN),
                })
                .collect();
        }
        let comment_box = comments.filter(|_| discussion).map(|c| {
            let ck = |label: &str, x: f32| {
                let mut b = Checkbox::new((x, 0.0), label.to_string(), false);
                b.scale = 0.7;
                b
            };
            let mut show = ck("Show Comments", 0.0);
            show.on = c.show;
            CommentBox {
                tex: skin.find_flags("commentbox", 1).map(sp),
                texts: Texts::new(res),
                boxes: Checkbox::boxes(skin),
                fade: (0.0, 0.0, f64::MIN),
                text: PLACEHOLDER.into(),
                edit: TextEdit::default(),
                focus: false,
                focus_at: 0.0,
                enabled: true,
                sized: false,
                checks: [
                    ck("Difficulty", 250.0),
                    ck("Song", 170.0),
                    ck("Player", 90.0),
                ],
                online: c.online,
                show,
                target: None,
                counts: [0; 3],
                supporter: c.supporter,
                colour: None,
                commit_start: 0,
                requested: false,
                press: None,
                tip: None,
            }
        });
        let mut o = Self {
            marquee,
            unranked,
            brief: false,
            drawn: None,
            start: now,
            hidden: false,
            buttons,
            textures,
            speed: Speed::Normal,
            discussion_open: false,
            exporting: false,
            pushed: None,
            comment_box,
            shown: vec![],
            prev_buttons: 0,
            last_vw: 640.0,
        };
        o.retexture();
        o
    }

    /// The comments are to be fetched now (stable asks at the start when they are shown).
    pub fn fetch_at_start(&mut self) -> bool {
        self.comment_box
            .as_mut()
            .is_some_and(|b| b.show.on && !std::mem::replace(&mut b.requested, true))
    }

    /// The comment box has the keyboard.
    pub fn typing(&self) -> bool {
        self.comment_box.as_ref().is_some_and(|b| b.focus)
    }

    /// The hovered control's tooltip.
    pub fn tooltip(&self) -> Option<&'static str> {
        self.comment_box.as_ref().and_then(|b| b.tip)
    }

    /// The colour picked for the next comment.
    pub fn set_colour(&mut self, c: [u8; 3]) {
        if let Some(b) = &mut self.comment_box {
            b.colour = Some(c)
        }
    }

    /// The fetched comments arrive: placed on screen (once), the checkboxes count them.
    pub fn comments_arrived(&mut self, comments: &[Comment], h: f32) {
        let Some(b) = &mut self.comment_box else {
            return;
        };
        if comments.is_empty() || !self.shown.is_empty() {
            return;
        }
        let vw = 640.0f32.max(self.last_vw);
        let (mut top, mut top_end, mut bottom, mut bottom_end) = (80.0f32, 0, 420.0f32, 0);
        for c in comments {
            let mut ms = c.display_ms();
            b.counts[c.target as usize] += 1;
            let upper = c.target != Target::Replay;
            if upper {
                if top_end == 0 || top_end < c.time || top > 300.0 {
                    (top, top_end) = (80.0, c.time + ms)
                }
            } else if bottom_end == 0 || bottom_end < c.time || bottom < 300.0 {
                (bottom, bottom_end) = (420.0, c.time + ms)
            }
            let mut parts = c.format.split('|');
            let (mut size, mut colour, mut pop) = (14.0, [255; 3], None);
            match parts.next().unwrap_or("") {
                "player" => {
                    (colour, size, pop) = ([33, 246, 22], 18.0, Some(440.0));
                    ms = ms.clamp(3000, 5000)
                }
                "creator" => {
                    (colour, size, pop) = ([51, 224, 255], 18.0, Some(40.0));
                    ms = ms.clamp(3000, 5000)
                }
                "bat" => (colour, size) = ([255, 69, 0], 20.0),
                "subscriber" => (colour, size) = ([255, 223, 46], 17.0),
                _ => {}
            }
            if let Some(hex) = parts.next() {
                colour = hex_colour(hex)
            }
            let (tw, th) = b
                .texts
                .img(&c.text, size, 1, true, h)
                .map_or((0.0, 0.0), |i| {
                    (i.w as f32 * 480.0 / h, i.h as f32 * 480.0 / h)
                });
            let shown = match pop {
                Some(y) => Shown {
                    text: c.text.clone(),
                    size,
                    colour,
                    from: c.time,
                    to: c.time + ms + 100,
                    scroll: None,
                    x: crate::half_width_scaled(vw),
                    y,
                },
                None => {
                    let y = if upper { top } else { bottom };
                    if upper {
                        top += th
                    } else {
                        bottom -= th
                    }
                    Shown {
                        text: c.text.clone(),
                        size,
                        colour,
                        from: c.time,
                        to: c.time + ms,
                        scroll: Some((crate::width_scaled(vw) + tw / 2.0, -tw / 2.0)),
                        x: 0.0,
                        y,
                    }
                }
            };
            self.shown.push(shown);
        }
        b.update_counts();
    }

    /// The posted comment was answered (or failed): counted, the box asks to wait.
    pub fn comment_sent(&mut self) {
        let Some(b) = &mut self.comment_box else {
            return;
        };
        if let Some(t) = b.target {
            b.counts[t as usize] += 1
        }
        b.update_counts();
        b.text = "Please wait before commenting again...".into();
    }

    fn retexture(&mut self) {
        for b in &mut self.buttons {
            let name = match b.kind {
                Button::Collections => "overlay-collections",
                Button::Discussion => {
                    if self.discussion_open {
                        "overlay-discussion2"
                    } else {
                        "overlay-discussion"
                    }
                }
                Button::Speed => self.speed.texture(),
                Button::End => "overlay-endreplay",
                Button::Export => {
                    if self.exporting {
                        "overlay-export-off"
                    } else {
                        "overlay-export"
                    }
                }
            };
            b.img = self.textures.get(name).cloned();
        }
    }

    /// H while watching.
    pub fn toggle(&mut self) {
        if self.marquee.is_some() {
            self.hidden = !self.hidden
        }
    }

    /// The load completed on a play with mods: the buttons make room for the mod icons.
    pub fn push_down(&mut self, now: f64) {
        if self.pushed.is_none() {
            self.pushed = Some(now)
        }
    }

    /// A video export is running: the Export button is grey and ignores clicks.
    pub fn set_exporting(&mut self, on: bool) {
        if self.exporting != on {
            self.exporting = on;
            self.retexture()
        }
    }

    /// The speed button's next step (its click or F); returns the new speed.
    pub fn speed(&self) -> Speed {
        self.speed
    }
    pub fn next_speed(&mut self) -> Speed {
        self.speed = self.speed.next();
        self.retexture();
        self.speed
    }

    /// The discussion button: its comment box opens / closes.
    fn toggle_discussion(&mut self, now: f64) {
        self.discussion_open = !self.discussion_open;
        self.retexture();
        if let Some(b) = &mut self.comment_box {
            b.fade = (
                b.alpha(now),
                if self.discussion_open { 1.0 } else { 0.0 },
                now,
            )
        }
    }

    /// The buttons' current downward move (virtual units).
    fn push(&self, now: f64) -> f32 {
        self.pushed.map_or(0.0, |at| {
            let k = ((now - at) / 500.0).clamp(0.0, 1.0) as f32;
            55.0 * (1.0 - (1.0 - k) * (1.0 - k))
        })
    }

    /// Window px of each button's centre and its size.
    fn rects(&self, (w, h): (f32, f32), now: f64) -> Vec<(f32, f32, f32, f32)> {
        let r = h / 480.0;
        let push = self.push(now);
        self.buttons
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let (iw, ih) = b.img.as_ref().map_or((0.0, 0.0), |s| {
                    let k = r * 0.625 / s.scale as f32;
                    (s.img.w as f32 * k, s.img.h as f32 * k)
                });
                (w - 40.0 * r, (85.0 + 20.0 * i as f32 + push) * r, iw, ih)
            })
            .collect()
    }

    /// One frame of input; returns what the game has to do.
    pub fn update(&mut self, now: f64, i: &In) -> Vec<Event> {
        let (w, h) = (i.size.0 as f32, i.size.1 as f32);
        self.last_vw = w / (h / 480.0);
        let mouse = i.mouse.filter(|_| !self.hidden && !i.cinema);
        let press = i.buttons & !self.prev_buttons & 3 != 0;
        let release = self.prev_buttons & !i.buttons & 3 != 0;
        self.prev_buttons = i.buttons;
        let mut out = vec![];
        // the comment box first (it is above the buttons)
        let by = self.button_y(Button::Discussion) + self.push(now);
        if let Some(b) = &mut self.comment_box {
            let vm = mouse.map(|(x, y)| (x * 480.0 / h, y * 480.0 / h));
            b.update(now, vm, press, release, i, (self.last_vw, h), by, &mut out);
        }
        // a press the comment box used (or that dropped its focus) still reaches the buttons, like stable's separate handlers
        let rects = self.rects((w, h), now);
        for (b, &(cx, cy, bw, bh)) in self.buttons.iter_mut().zip(&rects) {
            let hov = b.img.is_some()
                && !(b.kind == Button::Export && self.exporting)
                && mouse
                    .is_some_and(|(x, y)| (x - cx).abs() <= bw / 2.0 && (y - cy).abs() <= bh / 2.0);
            if hov != b.hovered {
                b.hovered = hov;
                b.tint = (tint_at(b.tint, now), if hov { HOVER } else { WHITE }, now);
            }
            if hov && press {
                crate::click::landed();
                out.push(Event::Clicked(b.kind))
            }
        }
        if out.contains(&Event::Clicked(Button::Discussion)) {
            self.toggle_discussion(now)
        }
        out
    }

    /// A button's base y (virtual units, before the push).
    fn button_y(&self, kind: Button) -> f32 {
        85.0 + 20.0
            * self
                .buttons
                .iter()
                .position(|b| b.kind == kind)
                .unwrap_or(0) as f32
    }

    /// osmium's: `play-unranked` fades out over 2000 ms once it has been on screen for 5000 (its own unranked plays; stable's keep it up).
    pub fn unranked_briefly(&mut self) {
        self.brief = true
    }

    /// The unranked sprite's alpha at `now` (first drawn at `drawn`).
    fn unranked_alpha(&self, now: f64, drawn: f64) -> f32 {
        let gone = if self.brief {
            (now - drawn - 5000.0) / 2000.0
        } else {
            0.0
        };
        (((now - self.start) / 2000.0).clamp(0.0, 1.0) - gone.clamp(0.0, 1.0)) as f32
    }

    /// Under the cursor (`cv.cursor`), above everything else. `hud`: the HUD layer's alpha; `cinema`: everything here is hidden.
    /// `song`: the song time (the comments run on it); `at`: the command index to draw at (stable's replay overlay is under the
    /// HUD and the key overlay, above the scoreboard), else under the cursor.
    pub fn draw(
        &mut self,
        cv: &mut Canvas,
        now: f64,
        song: i32,
        hud: f32,
        cinema: bool,
        at: Option<usize>,
    ) {
        if cinema {
            return;
        }
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let el = now - self.start;
        let drawn = *self.drawn.get_or_insert(now);
        let mut cmds = vec![];
        if let Some(m) = self.marquee.as_mut().filter(|_| !self.hidden) {
            if m.img.as_ref().is_none_or(|(at, _)| *at != cv.h) {
                // stable's text px for a size at this window height (as the other UI texts)
                // (Aller Light from 20 pt, plain Aller below)
                let pt = 13.0 * h / 768.0;
                let px = pt * 4.0 / 3.0;
                m.img = m.font[(pt >= 20.0) as usize]
                    .as_ref()
                    .or(m.font[0].as_ref())
                    .and_then(|f| crate::select::wrapped_text(f, &m.text, px, None))
                    .map(|i| (cv.h, Arc::new(crate::dialog::shadowed(&i, pt))));
            }
            if let Some((_, img)) = &m.img {
                let (iw, ih) = (img.w as f32, img.h as f32);
                let (vw, tw) = (crate::width_scaled(w / r), iw / r);
                let dur = (tw * 52.0).trunc() as f64;
                let k = if dur > 0.0 {
                    (el.max(0.0) % dur / dur) as f32
                } else {
                    0.0
                };
                let x = vw + (-tw - vw) * k;
                cmds.push(Cmd::Sprite {
                    img: img.clone(),
                    cx: (x * r).round() + iw / 2.0,
                    cy: (60.0 * r).round() + ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: (el / 4000.0).clamp(0.0, 1.0) as f32,
                    additive: false,
                });
            }
        }
        if let Some(s) = &self.unranked {
            let k = r * 0.625 / s.scale as f32;
            let (sw, sh) = (s.img.w as f32 * k, s.img.h as f32 * k);
            cmds.push(Cmd::Sprite {
                img: s.img.clone(),
                cx: w / 2.0,
                cy: 45.0 * r,
                w: sw,
                h: sh,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: self.unranked_alpha(now, drawn) * hud,
                additive: false,
            });
        }
        if !self.hidden {
            // comments (depth 0.8), the comment box (0.95), then the buttons (1), drawn on a scratch list
            let mut sc = Canvas::new(cv.w, cv.h, 0);
            sc.cmds = std::mem::take(&mut cmds);
            let show = self.comment_box.as_ref().is_some_and(|b| b.show.on);
            if let (Some(b), true) = (self.comment_box.as_mut(), show) {
                for c in &self.shown {
                    if song < c.from || song > c.to {
                        continue;
                    }
                    let Some(img) = b.texts.img(&c.text, c.size, 1, true, h) else {
                        continue;
                    };
                    match c.scroll {
                        Some((x0, x1)) => {
                            let k = (song - c.from) as f32 / (c.to - c.from).max(1) as f32;
                            put(
                                &mut sc,
                                &img,
                                (x0 + (x1 - x0) * k, c.y),
                                (0.5, 0.0),
                                c.colour,
                                1.0,
                            );
                        }
                        None => {
                            let dt = (song - c.from) as f32;
                            let (a, k) = (
                                (dt / 200.0).clamp(0.0, 1.0),
                                1.8 - 0.8 * ease_out(dt / 200.0),
                            );
                            let (iw, ih) = (img.w as f32 * k, img.h as f32 * k);
                            sc.cmds.push(Cmd::Sprite {
                                img: img.clone(),
                                cx: c.x * r,
                                cy: c.y * r + ih / 2.0,
                                w: iw,
                                h: ih,
                                ang: 0.0,
                                uv: [0.0, 0.0, 1.0, 1.0],
                                tint: c.colour.map(|v| v as f32 / 255.0),
                                alpha: a,
                                additive: false,
                            });
                        }
                    }
                }
            }
            let by = self.button_y(Button::Discussion) + self.push(now);
            if let Some(b) = &mut self.comment_box {
                b.draw(&mut sc, now, by)
            }
            let a = (el / 500.0).clamp(0.0, 1.0) as f32;
            for (b, (cx, cy, bw, bh)) in self.buttons.iter().zip(self.rects((w, h), now)) {
                let Some(s) = &b.img else { continue };
                sc.cmds.push(Cmd::Sprite {
                    img: s.img.clone(),
                    cx,
                    cy,
                    w: bw,
                    h: bh,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: tint_at(b.tint, now),
                    alpha: a,
                    additive: false,
                });
            }
            cmds = sc.cmds;
        }
        let at = at.or(cv.cursor).unwrap_or(cv.cmds.len()).min(cv.cmds.len());
        if let Some(c) = cv.cursor.as_mut().filter(|c| **c >= at) {
            *c += cmds.len()
        }
        cv.cmds.splice(at..at, cmds);
    }
}

/// The Export button in the built-in buttons' look: `overlay-endreplay`'s frame and gradient (its border is `scale` texels wide), a
/// video camera icon where its cross is and "Export" in white Aller Bold where its label is.
fn export_button(base: &Sp, res: &[&Resources]) -> Option<Sp> {
    let font = |n: &str| {
        res.iter()
            .find_map(|r| r.bytes(n))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
    };
    let (label, icons) = (font("Aller_Bd")?, font("FontAwesome")?);
    let (w, h, b) = (
        base.img.w as usize,
        base.img.h as usize,
        base.scale.max(1) as usize,
    );
    if w <= 2 * b || h <= 2 * b {
        return None;
    }
    let mut rgba = base.img.rgba.clone();
    // the inside: every row in its gradient colour (the row's first inner texel), over the old icon and label
    for y in b..h - b {
        let row: [u8; 4] = rgba[(y * w + b) * 4..][..4].try_into().ok()?;
        for x in b..w - b {
            rgba[(y * w + x) * 4..][..4].copy_from_slice(&row)
        }
    }
    // measured off the built-in buttons (@2x, 178×50): labels' ink starts at x 52 with an 18 px cap height on baseline 35; icons are
    // solid and fill a ~30×20 box centred at (23, 24.5)
    let (sx, sy) = (w as f32 / 178.0, h as f32 / 50.0);
    // the size whose `ch` is `tall` px high
    let fit = |f: &fontdue::Font, ch: char, tall: f32| {
        tall * tall / (f.metrics(ch, tall).height as f32).max(1.0)
    };
    let px = fit(&label, 'E', 18.0 * sy);
    stamp(
        &mut rgba,
        (w, h),
        &label,
        "Export",
        px,
        52.0 * sx - label.metrics('E', px).xmin as f32,
        35.0 * sy,
    );
    // FontAwesome's video camera: solid like the others' icons
    let icon = '\u{f03d}';
    let ipx = fit(&icons, icon, 20.0 * sy);
    let m = icons.metrics(icon, ipx);
    stamp(
        &mut rgba,
        (w, h),
        &icons,
        &icon.to_string(),
        ipx,
        23.0 * sx - m.width as f32 / 2.0 - m.xmin as f32,
        24.5 * sy + m.height as f32 / 2.0 + m.ymin as f32,
    );
    Some(Sp {
        img: Arc::new(Image {
            w: w as u32,
            h: h as u32,
            rgba,
        }),
        scale: base.scale,
    })
}

/// A button's disabled look: its colours as dark greys.
fn greyed(s: &Sp) -> Sp {
    let mut rgba = s.img.rgba.clone();
    for p in rgba.chunks_exact_mut(4) {
        let g = (p[..3].iter().map(|&c| c as u32).sum::<u32>() / 6) as u8;
        p[..3].fill(g);
    }
    Sp {
        img: Arc::new(Image {
            w: s.img.w,
            h: s.img.h,
            rgba,
        }),
        scale: s.scale,
    }
}

/// White `text` blended into straight-alpha RGBA, from `x` on a baseline at `baseline` (px).
fn stamp(
    rgba: &mut [u8],
    (w, h): (usize, usize),
    font: &fontdue::Font,
    text: &str,
    px: f32,
    mut x: f32,
    baseline: f32,
) {
    for ch in text.chars() {
        let (m, cov) = font.rasterize(ch, px);
        let (x0, y0) = (
            x.round() as i32 + m.xmin,
            baseline as i32 - m.height as i32 - m.ymin,
        );
        for gy in 0..m.height {
            for gx in 0..m.width {
                let (px_, py) = (x0 + gx as i32, y0 + gy as i32);
                if px_ < 0 || py < 0 || px_ as usize >= w || py as usize >= h {
                    continue;
                }
                let k = cov[gy * m.width + gx] as f32 / 255.0;
                let p = &mut rgba[(py as usize * w + px_ as usize) * 4..][..4];
                for c in &mut p[..3] {
                    *c = (*c as f32 * (1.0 - k) + 255.0 * k).round() as u8
                }
                p[3] = (p[3] as f32 * (1.0 - k) + 255.0 * k).round() as u8;
            }
        }
        x += m.advance_width;
    }
}

const TIPS: [&str; 3] = [
    "Comment on this particular difficulty",
    "Comment on this collection of beatmaps or the song",
    "Comment on the current replay (the specific person playing)",
];

/// "#,0": thousands separated by commas.
fn grouped(n: i32) -> String {
    let d = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c)
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// The comment box's parts (virtual units) for the discussion button at `by` on a screen `vw` wide.
struct Layout {
    right: f32,
    top: f32,
    width: f32,
    text: (f32, f32),
    text_w: f32,
    opts: (f32, f32),
}

impl CommentBox {
    fn alpha(&self, now: f64) -> f32 {
        let (f, t, at) = self.fade;
        f + (t - f) * ((now - at) / 100.0).clamp(0.0, 1.0) as f32
    }

    fn layout(&self, vw: f32, by: f32) -> Layout {
        let width = self
            .tex
            .as_ref()
            .map_or(411.0, |t| t.img.w as f32 / t.scale as f32)
            * 0.625;
        let (right, top) = (vw - 70.0, by - 24.0);
        Layout {
            right,
            top,
            width,
            text: (right - width + 6.0, top + 23.0),
            text_w: width - 24.0,
            opts: (right - 250.0, top + 32.5 + 5.0),
        }
    }

    fn update_counts(&mut self) {
        let [m, s, r] = self.counts;
        self.checks[0].label = format!("Difficulty ({})", grouped(m));
        self.checks[1].label = format!("Song ({})", grouped(s));
        self.checks[2].label = format!("Player ({})", grouped(r));
    }

    /// Checkbox `k` with its position for this layout.
    fn place(&mut self, l: &Layout) {
        for (c, dx) in self.checks.iter_mut().zip([250.0, 170.0, 90.0]) {
            c.pos = (l.right - dx, l.top + 5.0)
        }
        self.show.pos = l.opts;
    }

    /// The text's height (virtual units) and a single line's.
    fn text_h(&mut self, l: &Layout, h: f32) -> (f32, f32) {
        let k = 480.0 / h;
        let one = self
            .texts
            .img("Ag", 12.0, 1, false, h)
            .map_or(13.6, |i| i.h as f32 * k);
        let t = if self.text.is_empty() {
            one
        } else {
            self.texts
                .img_wrapped(&self.text, 12.0, 1, false, h, Some(l.text_w))
                .map_or(one, |i| i.h as f32 * k)
        };
        (t, one)
    }

    /// pTextBox's focus: the placeholder goes, the play pauses (the comment's time is the song time then).
    fn focus_got(&mut self, now: f64, i: &In, out: &mut Vec<Event>) {
        if self.focus {
            return;
        }
        (self.focus, self.focus_at, self.sized) = (true, now, true);
        if self.text == PLACEHOLDER {
            self.text.clear()
        }
        self.edit = TextEdit::default();
        if !i.paused {
            out.push(Event::Pause);
            self.commit_start = i.song
        }
    }

    /// The focus goes (`success`: Enter): stable's commit.
    fn focus_lost(&mut self, success: bool, now: f64, i: &In, out: &mut Vec<Event>) {
        if !self.focus {
            return;
        }
        self.focus = false;
        out.push(Event::Sound("key-confirm"));
        if self.target.is_none() && success {
            out.push(Event::Notice(
                "Select a target for your comment first!".into(),
                1500.0,
            ));
            self.focus_got(now, i, out);
            return;
        }
        if success && !self.text.is_empty() {
            let colour = self
                .colour
                .filter(|&c| c != [255; 3])
                .map(|[r, g, b]| format!("{r:02X}{g:02X}{b:02X}"));
            out.push(Event::Post {
                target: self.target.unwrap_or(Target::Map),
                text: self.text.clone(),
                colour,
                time: self.commit_start,
            });
            self.enabled = false;
            self.text = "Sending...".into();
        }
        if self.text.is_empty() {
            self.text = PLACEHOLDER.into()
        }
        if i.paused {
            out.push(Event::Unpause)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update(
        &mut self,
        now: f64,
        m: Option<(f32, f32)>,
        press: bool,
        release: bool,
        i: &In,
        (vw, h): (f32, f32),
        by: f32,
        out: &mut Vec<Event>,
    ) {
        if !self.enabled && i.song - self.commit_start > 5000 {
            (self.text, self.enabled) = (PLACEHOLDER.into(), true)
        }
        let l = self.layout(vw, by);
        self.place(&l);
        let visible = self.alpha(now) > 0.0;
        let (th, _) = self.text_h(&l, h);
        let in_text = |p: (f32, f32)| {
            p.0 >= l.text.0 && p.0 <= l.text.0 + l.text_w && p.1 >= l.text.1 && p.1 <= l.text.1 + th
        };
        let checks = if self.online { 3 } else { 2 };
        let label_w: Vec<f32> = (0..3)
            .map(|k| self.texts.width(&self.checks[k].label, 10.5, 0, h))
            .collect();
        let show_w = self.texts.width(&self.show.label, 10.5, 0, h);
        let supporter = self.supporter;
        let swatch = |p: (f32, f32)| {
            supporter
                && p.0 >= l.opts.0 + 124.0
                && p.0 < l.opts.0 + 124.0 + SWATCH
                && p.1 >= l.opts.1 + 1.0
                && p.1 < l.opts.1 + 1.0 + SWATCH
        };
        self.tip = m
            .filter(|_| visible)
            .and_then(|p| (0..checks).find(|&k| self.checks[k].hit(p, label_w[k])))
            .map(|k| TIPS[k]);
        // any press outside the focused box drops the focus (no commit)
        if press && self.focus && !m.is_some_and(in_text) {
            self.focus_lost(false, now, i, out)
        }
        if press {
            self.press = m.filter(|_| visible).and_then(|p| {
                let what = if self.enabled && in_text(p) {
                    Some(Press::Text)
                } else if let Some(k) = (0..checks).find(|&k| self.checks[k].hit(p, label_w[k])) {
                    Some(Press::Check(k))
                } else if self.show.hit(p, show_w) {
                    Some(Press::Show)
                } else {
                    if swatch(p) {
                        out.push(Event::PickColour)
                    }
                    None
                };
                if what.is_some() {
                    crate::click::landed()
                }
                what.map(|w| (w, p))
            });
        }
        // controls click on the release, within 10 units of the press
        if release {
            if let Some((what, at)) = self.press.take() {
                let near = m.is_some_and(|p| (p.0 - at.0).hypot(p.1 - at.1) < 10.0);
                let mut sounds = vec![];
                match what {
                    _ if !near => {}
                    Press::Text => self.focus_got(now, i, out),
                    Press::Check(k) => {
                        self.checks[k].click(now, &mut sounds);
                        self.target = Some([Target::Map, Target::Song, Target::Replay][k]);
                        for (j, c) in self.checks.iter_mut().enumerate() {
                            c.set(j == k, now)
                        }
                    }
                    Press::Show => {
                        self.show.click(now, &mut sounds);
                        out.push(Event::ShowComments(self.show.on));
                        if !std::mem::replace(&mut self.requested, true) {
                            out.push(Event::Fetch)
                        }
                    }
                }
                out.extend(sounds.into_iter().map(Event::Sound));
            }
        }
        if self.focus {
            let mut keys = vec![];
            for e in i.edits {
                match e.key {
                    Key::Enter => {
                        self.focus_lost(true, now, i, out);
                        break;
                    }
                    Key::Escape => {
                        self.focus_lost(false, now, i, out);
                        break;
                    }
                    _ => keys.push(e.clone()),
                }
            }
            if self.focus {
                out.extend(
                    self.edit
                        .apply(&mut self.text, &keys, true, BOX_TEXT_LIMIT)
                        .into_iter()
                        .map(Event::Sound),
                )
            }
        }
    }

    fn draw(&mut self, cv: &mut Canvas, now: f64, by: f32) {
        let a = self.alpha(now);
        if a <= 0.0 {
            return;
        }
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let l = self.layout(cv.w as f32 / r, by);
        self.place(&l);
        let (th, one) = self.text_h(&l, h);
        let grow = if self.sized { (th - one).max(0.0) } else { 0.0 };
        if let Some(t) = &self.tex {
            let rows = t.img.h as f32 / t.scale as f32;
            let x0 = (l.right - l.width) * r;
            let mut part = |y: f32, from: f32, to: f32, hgt: f32| {
                if hgt <= 0.0 {
                    return;
                }
                cv.cmds.push(Cmd::Sprite {
                    img: t.img.clone(),
                    cx: x0 + l.width * r / 2.0,
                    cy: (y + hgt / 2.0) * r,
                    w: l.width * r,
                    h: hgt * r,
                    ang: 0.0,
                    uv: [0.0, from / rows, 1.0, to.min(rows) / rows],
                    tint: [1.0; 3],
                    alpha: a,
                    additive: false,
                });
            };
            // top 52 rows, one row stretched over the extra text lines, then the rest
            part(l.top, 0.0, 52.0, 52.0 * 0.625);
            part(l.top + 32.5, 52.0, 53.0, grow);
            part(l.top + 32.5 + grow, 53.0, rows, (rows - 53.0) * 0.625);
        }
        let (bg, bg_a) = if self.focus {
            ([50.0; 3], 200.0)
        } else {
            ([51.0, 197.0, 234.0], 150.0)
        };
        cv.rect(
            l.text.0 * r,
            l.text.1 * r,
            (l.text.0 + l.text_w) * r,
            (l.text.1 + th) * r,
            bg,
            bg_a / 255.0 * a,
            false,
        );
        crate::text_edit::text_box(
            [l.text.0, l.text.1, l.text.0 + l.text_w, l.text.1 + th],
            r,
            &self.text,
            false,
        );
        let text = self.text.clone();
        if let Some(img) = self
            .texts
            .img_wrapped(&text, 12.0, 1, false, h, Some(l.text_w))
        {
            put(
                cv,
                &img,
                l.text,
                (0.0, 0.0),
                if self.enabled { [255; 3] } else { [180; 3] },
                a,
            )
        }
        if self.focus && text.chars().count() != BOX_TEXT_LIMIT {
            let pre = self.edit.before_caret(&text).to_string();
            // past the first line the cursor hides, as in stable
            if pre.is_empty() || self.texts.width(&pre, 12.0, 1, h) - 3.0 < l.text_w {
                text_cursor(
                    cv,
                    &mut self.texts,
                    &pre,
                    12.0,
                    l.text,
                    self.focus_at,
                    now,
                    a,
                )
            }
        }
        for k in 0..if self.online { 3 } else { 2 } {
            self.checks[k].draw(cv, now, (&self.boxes.0, &self.boxes.1), &mut self.texts, a)
        }
        self.show
            .draw(cv, now, (&self.boxes.0, &self.boxes.1), &mut self.texts, a);
        if self.supporter {
            let c = self.colour.unwrap_or([255; 3]).map(f32::from);
            let (x, y) = (l.opts.0 + 124.0, l.opts.1 + 1.0);
            cv.rect(
                x * r,
                y * r,
                (x + SWATCH) * r,
                (y + SWATCH) * r,
                c,
                a,
                false,
            );
            if let Some(img) = self.texts.img("Colour", 10.5, 0, true, h) {
                put(
                    cv,
                    &img,
                    (l.opts.0 + 94.0, l.opts.1 + 2.0),
                    (0.0, 0.0),
                    [255; 3],
                    a,
                )
            }
        }
    }
}

/// stable's display title: "Artist - Title [Version]" ("Title [Version]" without an artist; the map's file name without either).
pub fn display_title(artist: &str, title: &str, version: &str, file: &str) -> String {
    let v = if version.is_empty() {
        String::new()
    } else {
        format!(" [{version}]")
    };
    if !artist.is_empty() {
        format!("{artist} - {title}{v}")
    } else if !title.is_empty() {
        format!("{title}{v}")
    } else {
        file.to_string()
    }
}

#[test]
fn comments_parse_like_stable() {
    let c = parse_comments("5000\tsong\tbat\tnice\n0\tmap\t\tdropped\n1200\tREPLAY\tplayer|00FF00\twow\nbad line\n300\tother\t\tx\n");
    assert_eq!(
        c.iter().map(|c| (c.time, c.target)).collect::<Vec<_>>(),
        vec![(1200, Target::Replay), (5000, Target::Song)]
    );
    assert_eq!(c[0].display_ms(), 4180);
    assert_eq!(hex_colour("00FF00"), [0, 255, 0]);
    assert_eq!(hex_colour("zz"), [255; 3]);
    assert_eq!(grouped(1234567), "1,234,567");
}

#[test]
fn comment_box_commits_like_stable() {
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &[],
        hires: false,
    };
    let mut o = ReplayOverlay::new(
        &skin,
        &[],
        Some("p"),
        "t",
        false,
        Some(CommentSetup {
            online: true,
            supporter: false,
            show: false,
        }),
        false,
        0.0,
    );
    let b = o.comment_box.as_mut().unwrap();
    let i = In {
        mouse: None,
        buttons: 0,
        edits: &[],
        song: 1000,
        paused: false,
        size: (640, 480),
        cinema: false,
    };
    let mut out = vec![];
    b.focus_got(0.0, &i, &mut out);
    assert_eq!((b.text.as_str(), out.clone()), ("", vec![Event::Pause]));
    b.text = "hi".into();
    // Enter without a target keeps the focus
    let paused = In { paused: true, ..i };
    out.clear();
    b.focus_lost(true, 0.0, &paused, &mut out);
    assert!(b.focus && matches!(out[1], Event::Notice(..)));
    b.target = Some(Target::Song);
    out.clear();
    b.focus_lost(true, 0.0, &paused, &mut out);
    assert_eq!(
        out,
        vec![
            Event::Sound("key-confirm"),
            Event::Post {
                target: Target::Song,
                text: "hi".into(),
                colour: None,
                time: 1000
            },
            Event::Unpause
        ]
    );
    assert!(!b.enabled && b.text == "Sending...");
    o.comment_sent();
    let b = o.comment_box.as_mut().unwrap();
    assert_eq!(b.checks[1].label, "Song (1)");
    // enabled again 5000 song ms after the focus
    let mut out = vec![];
    b.update(
        0.0,
        None,
        false,
        false,
        &In { song: 6001, ..i },
        (640.0, 480.0),
        105.0,
        &mut out,
    );
    assert!(b.enabled && b.text == PLACEHOLDER);
}

#[test]
fn export_button_is_off_while_exporting() {
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &[],
        hires: true,
    };
    let mut o = ReplayOverlay::new(&skin, &[], Some("osu!"), "t", false, None, true, 0.0);
    let img = Sp {
        img: Arc::new(Image {
            w: 178,
            h: 50,
            rgba: vec![255; 178 * 50 * 4],
        }),
        scale: 2,
    };
    for n in ["overlay-export", "overlay-export-off"] {
        o.textures.insert(n, img.clone());
    }
    o.retexture();
    // Export is the fourth button without Discussion: y 85 + 3 * 20
    let mut click = |o: &mut ReplayOverlay| {
        let mut i = In {
            mouse: Some((600.0, 145.0)),
            buttons: 1,
            edits: &[],
            song: 0,
            paused: false,
            size: (640, 480),
            cinema: false,
        };
        let e = o.update(0.0, &i);
        i.buttons = 0;
        o.update(0.0, &i);
        e
    };
    assert_eq!(click(&mut o), [Event::Clicked(Button::Export)]);
    o.set_exporting(true);
    assert_eq!(click(&mut o), []);
    o.set_exporting(false);
    assert_eq!(click(&mut o), [Event::Clicked(Button::Export)]);
}

#[test]
fn speed_cycles_like_stable() {
    let s = Speed::Normal.next();
    assert_eq!(
        (s, s.next(), s.next().next()),
        (Speed::Fast, Speed::Half, Speed::Normal)
    );
    // DT: 150 → 225 → 100 → 150, as stable's rate × 1.5, ÷ 1.5 ÷ 1.5, × 1.5
    assert!((1.5 * Speed::Half.factor() - 1.0).abs() < 1e-12);
}

#[test]
fn titles_like_stable() {
    assert_eq!(
        display_title("nekodex", "new beginnings", "Easy", "x.osu"),
        "nekodex - new beginnings [Easy]"
    );
    assert_eq!(display_title("", "t", "", "x.osu"), "t");
    assert_eq!(display_title("", "", "Hard", "x.osu"), "x.osu");
}

/// Stable's unranked sprite stays up for the whole play; osmium's own unranked plays fade it out after 5 s on screen, however long the load was.
#[test]
fn unranked_sprite_fades_out_only_when_brief() {
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &[],
        hires: false,
    };
    let mut o = ReplayOverlay::new(&skin, &[], None, "t", true, None, false, 0.0);
    let at = |o: &ReplayOverlay| {
        [1000.0, 10_000.0, 14_000.0, 16_000.0, 17_000.0, 90_000.0]
            .map(|t| o.unranked_alpha(t, 10_000.0))
    };
    assert_eq!(at(&o), [0.5, 1.0, 1.0, 1.0, 1.0, 1.0]);
    o.unranked_briefly();
    assert_eq!(at(&o), [0.5, 1.0, 1.0, 0.5, 0.0, 0.0]);
}
