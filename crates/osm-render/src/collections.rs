//! The collections dialog (beatmap options' "Manage Collections"): a pDialog titled "Collections" with a name box, a scroll area
//! listing every collection, and two options at y 320: "Delete the collection" (Red) and "Close" (Gray).
//! Look (640×480 units centred in the window, `ox` = (width − 640) / 2):
//! - name box: pTextBox 15 at (ox + 95, 35), 448 wide, placeholder "Select a collection or create a new one here..." (cut to 68 +
//!   "..."); a click focuses it and empties it; Enter (or a click elsewhere) makes a collection of the text (≤ 25 characters).
//! - scroll area (ox, 60) 550 × 250, one row 17 apart per collection (sorted, new ones last), at (ox + 95, 17·i): a read-only pTextBox 12
//!   448 × 15, black, 1-unit border YellowGreen when the map is in it (else white), "name (count)" (name cut to 40 + "..."), bold when
//!   selected, tinted (200,200,200) / white while hovered; pText 10 buttons 11 high at +(280, 2): Rename 35 (Orange, Orange border),
//!   +Set 30 and + 20 (Green, YellowGreen border), -Set 30 and - 20 (OrangeRed, DarkOrange border); the add buttons grey (150) when
//!   the map is in it, the remove ones when it isn't.
//! - a click on a row selects it (the dialog remembers the last one across openings); Rename edits its name in place (≤ 25, yellow
//!   border; Enter, Esc or a click outside the box keeps the text, empty = the old name; Rename again cancels). + / - add or remove the
//!   map, +Set / -Set every map of its folder, each with a centre message.
//!
//! The rows are not part of the dialog's fade: they show at once and go with it.
//! The list scrolls like stable's scroll areas: the wheel (100 per notch) and drag-scrolling (the content, or the 6-wide thumb, white /
//! YellowGreen hovered, fading in / out over 50 ms while the mouse is over the list or it scrolls).
use crate::dialog::{button_caps, button_tint, draw_button, out_bounce, prog, GRAY, RED};
use crate::draw::Canvas;
use crate::options::{Drag, Scroll};
use crate::select::cmp_text;
use crate::skinned::{ease_out, Sp};
use crate::text_edit::{Edit, TextEdit};
use crate::widgets::{put, Texts};
use osm_assets::{Resources, SkinLookup};
use std::collections::HashSet;

const ROW: f32 = 17.0;
const AREA: [f32; 4] = [0.0, 60.0, 550.0, 310.0];
const ROW_X: f32 = 95.0;
const BOX_W: f32 = 448.0;
const YELLOW_GREEN: [u8; 3] = [154, 205, 50];
const YELLOW: [u8; 3] = [255, 255, 0];
/// row buttons: (label, x, width, background, border, adds)
const BUTTONS: [(&str, f32, f32, [u8; 3], [u8; 3], Option<bool>); 5] = [
    (
        "General_Rename",
        280.0,
        35.0,
        [255, 165, 0],
        [255, 165, 0],
        None,
    ),
    ("+Set", 325.0, 30.0, [0, 128, 0], YELLOW_GREEN, Some(true)),
    ("+", 360.0, 20.0, [0, 128, 0], YELLOW_GREEN, Some(true)),
    (
        "-Set",
        385.0,
        30.0,
        [255, 69, 0],
        [255, 140, 0],
        Some(false),
    ),
    ("-", 420.0, 20.0, [255, 69, 0], [255, 140, 0], Some(false)),
];
const TIPS: [&str; 5] = [
    "",
    "CollectionSprites_AddSetToCollection",
    "CollectionSprites_AddToCollection",
    "CollectionSprites_RemoveSetFromCollection",
    "CollectionSprites_RemoveFromCollection",
];

/// The map the dialog works on (the selection when it opened).
#[derive(Clone, Default)]
pub struct Target {
    pub md5: String,
    /// MD5s of every map in its folder
    pub set: Vec<String>,
    /// `DisplayTitleFull` and the set name (`SortTitle`), for the messages
    pub title: String,
    pub set_title: String,
}

/// What the host should do.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// the collections changed: save them
    Changed,
    /// a centre message (1500 ms)
    Notice(String),
    /// "Delete the collection" with one selected: confirm, then `remove` it and `reopen`; Cancel `reopen`s
    AskDelete(String),
    /// the dialog closed (the carousel reloads a collection grouping)
    Closed,
}

/// One frame of input: mouse in window px, a button held, wheel notches (+ = up), key presses for the focused box, keys pressed this frame.
pub struct In<'a> {
    pub mouse: (f32, f32),
    pub buttons: i32,
    pub wheel: f32,
    pub edits: &'a [Edit],
    pub enter: bool,
    pub escape: bool,
    pub digit: Option<usize>,
}

struct Row {
    name: String,
    count: i32,
    selected: bool,
    renaming: bool,
    edit: String,
    hover: bool,
    /// a finished rename leaves the box on the text box's unfocused background (50,50,50,80) instead of black
    greyed: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Focus {
    Name,
    Row(usize),
}

pub struct CollectionDialog {
    texts: Texts,
    caps: Option<(Sp, Sp, Sp)>,
    loc: std::collections::HashMap<String, String>,
    /// opened at; closing (at, clicked option)
    at: f64,
    closed: Option<(f64, Option<usize>)>,
    open: bool,
    /// the last dialog's backdrop fading out under a reopened one
    prev: Option<f64>,
    pub collections: Vec<(String, Vec<String>)>,
    library: HashSet<String>,
    target: Target,
    rows: Vec<Row>,
    name: String,
    focus: Option<Focus>,
    focus_at: f64,
    /// the focused box's caret
    edit: TextEdit,
    /// the selected row's name, kept across openings
    current: Option<String>,
    scroll: Scroll,
    opt_hover: [(bool, f64); 2],
    flash: [f64; 2],
    pressed: Option<(Press, (f32, f32))>,
    prev_buttons: i32,
    last: f64,
    events: Vec<Event>,
    tip: Option<String>,
    /// "Delete the collection" without a selection: a new dialog follows this one
    reopen_after_close: bool,
    /// drag-scrolling; the scrollbar thumb: (shown, since, alpha then), hovered
    drag: Drag,
    thumb: (bool, f64, f32),
    thumb_hov: bool,
    /// sounds of the boxes' focus changes, played with the frame's
    out: Vec<&'static str>,
}

#[derive(Clone, Copy, PartialEq)]
enum Press {
    Opt(usize),
    Title(usize),
    Name,
}

impl CollectionDialog {
    /// The skin changed: its button sprites, keeping the state.
    pub fn reskin(&mut self, skin: &SkinLookup) {
        self.caps = button_caps(skin)
    }
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        Self {
            texts: Texts::new(res),
            caps: button_caps(skin),
            loc: Default::default(),
            at: 0.0,
            closed: None,
            open: false,
            prev: None,
            collections: vec![],
            library: HashSet::new(),
            target: Target::default(),
            rows: vec![],
            name: String::new(),
            focus: None,
            focus_at: 0.0,
            edit: TextEdit::default(),
            current: None,
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            opt_hover: [(false, f64::MIN); 2],
            flash: [f64::MIN; 2],
            pressed: None,
            prev_buttons: 0,
            last: f64::NAN,
            events: vec![],
            tip: None,
            reopen_after_close: false,
            drag: Drag::default(),
            thumb: (false, f64::MIN, 0.0),
            thumb_hov: false,
            out: vec![],
        }
    }

    fn l(&self, k: &str) -> String {
        self.loc.get(k).cloned().unwrap_or_else(|| k.to_string())
    }

    /// Opens on `collections` (in collection.db's sorted order) for `target`; `library`: MD5s of every installed map (rows count only those).
    pub fn show(
        &mut self,
        now: f64,
        collections: Vec<(String, Vec<String>)>,
        library: HashSet<String>,
        target: Target,
        loc: &std::collections::HashMap<String, String>,
    ) {
        (self.collections, self.library, self.target, self.loc) =
            (collections, library, target, loc.clone());
        self.reopen(now);
    }

    /// A fresh dialog on the same data (the previous one, if still showing, fades out under it).
    pub fn reopen(&mut self, now: f64) {
        if self.open {
            self.prev = Some(self.closed.map_or(now, |c| c.0))
        }
        let placeholder = self.l("Collection_EnterName");
        self.name = if placeholder.chars().count() > 68 {
            placeholder.chars().take(68).collect::<String>() + "..."
        } else {
            placeholder
        };
        self.rows = self
            .collections
            .iter()
            .map(|(n, maps)| Row {
                name: n.clone(),
                count: maps.iter().filter(|m| self.library.contains(*m)).count() as i32,
                selected: false,
                renaming: false,
                edit: String::new(),
                hover: false,
                greyed: false,
            })
            .collect();
        (self.at, self.closed, self.open, self.focus, self.pressed) = (now, None, true, None, None);
        (self.opt_hover, self.flash) = ([(false, f64::MIN); 2], [f64::MIN; 2]);
        self.scroll = Scroll {
            pos: 0.0,
            vel: 0.0,
            decay: -0.98,
            max: 0.0,
        };
    }

    /// On screen (or fading out).
    pub fn active(&self) -> bool {
        self.open
    }
    /// Takes input (not while fading out).
    pub fn taking_input(&self) -> bool {
        self.open && self.closed.is_none()
    }
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    pub fn tooltip(&self) -> Option<&str> {
        self.tip.as_deref()
    }
    /// `CollectionManager.Remove`
    pub fn remove(&mut self, name: &str) {
        self.collections.retain(|c| c.0 != name);
        if self.current.as_deref() == Some(name) {
            self.current = None
        }
        self.events.push(Event::Changed);
    }

    fn contains(&self, row: usize) -> bool {
        self.collections
            .iter()
            .find(|c| c.0 == self.rows[row].name)
            .is_some_and(|c| c.1.contains(&self.target.md5))
    }

    fn add_collection(&mut self, name: &str) -> bool {
        if self.collections.iter().any(|c| c.0 == name) {
            return false;
        }
        let at = self
            .collections
            .partition_point(|c| cmp_text(&c.0, name).is_lt());
        self.collections.insert(at, (name.to_string(), vec![]));
        true
    }

    fn add_to(&mut self, name: &str, md5: &str) -> bool {
        if !self.collections.iter().any(|c| c.0 == name) {
            self.add_collection(name);
        }
        let c = self.collections.iter_mut().find(|c| c.0 == name).unwrap();
        if c.1.iter().any(|m| m == md5) {
            return false;
        }
        c.1.push(md5.to_string());
        true
    }

    fn close(&mut self, now: f64, clicked: Option<usize>, sounds: &mut Vec<&'static str>) {
        // the boxes' disposal ends their editing: a rename in progress is kept
        if let Some(f) = self.focus {
            self.focus_lost(f, false, sounds)
        }
        self.closed = Some((now, clicked));
        self.events.push(Event::Closed);
    }

    fn focus_got(&mut self, f: Focus, now: f64) {
        if self.focus == Some(f) {
            return;
        }
        self.focus = Some(f);
        self.focus_at = now;
        self.edit = TextEdit::default();
        if f == Focus::Name {
            self.name.clear()
        }
    }

    /// A text box loses focus and commits (`ok`: Enter or a click elsewhere; the name box only acts on those, a rename on any).
    fn focus_lost(&mut self, f: Focus, ok: bool, sounds: &mut Vec<&'static str>) {
        if self.focus != Some(f) {
            return;
        }
        self.focus = None;
        sounds.push("key-confirm");
        match f {
            Focus::Name => {
                if ok && !self.name.is_empty() {
                    let placeholder = self.l("Collection_EnterName");
                    let text = std::mem::replace(&mut self.name, placeholder);
                    if self.add_collection(&text) {
                        self.rows.push(Row {
                            name: text,
                            count: 0,
                            selected: false,
                            renaming: false,
                            edit: String::new(),
                            hover: false,
                            greyed: false,
                        });
                        self.events.push(Event::Changed);
                    }
                }
            }
            Focus::Row(i) => {
                self.rows[i].greyed = true;
                if !self.rows[i].renaming {
                    return;
                }
                let old = self.rows[i].name.clone();
                let new = if self.rows[i].edit.is_empty() {
                    old.chars().take(25).collect()
                } else {
                    self.rows[i].edit.clone()
                };
                // stable's rename: remove the old collection, add the new name (an existing one takes the maps in), copy the maps over
                let maps = self
                    .collections
                    .iter()
                    .find(|c| c.0 == old)
                    .map(|c| c.1.clone());
                self.collections.retain(|c| c.0 != old);
                self.add_collection(&new);
                for m in maps.into_iter().flatten() {
                    self.add_to(&new, &m);
                }
                (self.rows[i].name, self.rows[i].renaming) = (new, false);
                self.events.push(Event::Changed);
                self.change_selection(i);
            }
        }
    }

    /// `ChangeSelection`: every other row is deselected (which cancels its rename).
    fn change_selection(&mut self, i: usize) {
        for j in 0..self.rows.len() {
            if j != i {
                self.deselect(j)
            }
        }
        self.current = Some(self.rows[i].name.clone());
    }

    fn deselect(&mut self, j: usize) {
        self.rows[j].selected = false;
        self.set_renaming(j, false);
    }

    fn set_renaming(&mut self, i: usize, on: bool) {
        let was = self.rows[i].renaming;
        self.rows[i].renaming = on;
        if on {
            self.rows[i].edit = self.rows[i].name.clone();
            self.focus = None;
            self.focus_got(Focus::Row(i), self.last);
        } else if was && self.focus == Some(Focus::Row(i)) {
            // un-focusing a box that is no longer renaming commits nothing (the box still plays its commit sound)
            self.focus = None;
            self.out.push("key-confirm");
            self.rows[i].greyed = true;
        }
    }

    /// + / - / +Set / -Set on row `i`
    fn add_del(&mut self, i: usize, add: bool, set: bool) {
        if self.rows[i].renaming {
            self.set_renaming(i, false)
        }
        let name = self.rows[i].name.clone();
        let maps = if set {
            self.target.set.clone()
        } else {
            vec![self.target.md5.clone()]
        };
        let mut changed = false;
        for m in maps {
            let ok = if add {
                self.add_to(&name, &m)
            } else {
                self.collections
                    .iter_mut()
                    .find(|c| c.0 == name)
                    .is_some_and(|c| {
                        let n = c.1.len();
                        c.1.retain(|x| *x != m);
                        c.1.len() != n
                    })
            };
            if ok {
                self.rows[i].count += if add { 1 } else { -1 };
                changed = true
            }
        }
        if changed {
            let what = if set {
                self.target.set_title.clone()
            } else {
                self.target.title.clone()
            };
            let t = self
                .l(if add {
                    "CollectionSprites_Added"
                } else {
                    "CollectionSprites_Removed"
                })
                .replace("{0}", &what)
                .replace("{1}", &name);
            self.events.extend([Event::Notice(t), Event::Changed]);
        }
    }

    /// "Delete the collection" (option 1)
    fn delete_pressed(&mut self) {
        match self.current.clone() {
            Some(name) => self.events.push(Event::AskDelete(name)),
            None => {
                self.events.push(Event::Notice(
                    self.l("CollectionDialog_SelectACollectionFirst"),
                ));
                self.reopen_after_close = true
            }
        }
    }

    fn ox(vw: f32) -> f32 {
        (vw - 640.0) / 2.0
    }
    /// The scrollbar thumb (x, y, height) while the rows overflow: 6 wide, 8 from the area's right, view²/content − 4 high (≥ 14).
    fn thumb_rect(&self, ox: f32) -> Option<(f32, f32, f32)> {
        if self.scroll.max <= 0.0 {
            return None;
        }
        let view = AREA[3] - AREA[1];
        let th = (view / (self.scroll.max + view) * view - 4.0).max(14.0);
        Some((
            ox + AREA[2] - 8.0,
            AREA[1]
                + 2.0
                + self.scroll.pos.clamp(0.0, self.scroll.max) / self.scroll.max * (view - th - 4.0),
            th,
        ))
    }
    fn thumb_alpha(&self, now: f64) -> f32 {
        let (on, t, a0) = self.thumb;
        a0 + (if on { 1.0 } else { 0.0 } - a0) * prog(now, t, 50.0)
    }
    fn row_y(&self, i: usize) -> f32 {
        AREA[1] + ROW * i as f32 - self.scroll.pos
    }
    fn opt_xy(&self, i: usize, vw: f32, now: f64) -> (f32, f32) {
        let s = if i.is_multiple_of(2) { 40.0 } else { -40.0 };
        (
            crate::half_width_scaled(vw) - 230.0
                + s * (1.0 - out_bounce(prog(now, self.at + 60.0 * i as f64, 800.0))),
            320.0 + 50.0 * i as f32,
        )
    }
    fn name_h(&mut self, h: f32) -> f32 {
        self.texts
            .img("Ag", 15.0, 1, false, h)
            .map_or(15.0, |i| i.h as f32 * 480.0 / h)
    }

    pub fn update(&mut self, now: f64, i: &In, (w, h): (usize, usize)) -> Vec<&'static str> {
        let mut sounds = vec![];
        if let Some((t, _)) = self.closed {
            if now - t >= 600.0 {
                self.open = false
            }
        }
        if self.prev.is_some_and(|t| now - t >= 120.0) {
            self.prev = None
        }
        let dt = if self.last.is_nan() {
            0.0
        } else {
            (now - self.last) as f32
        };
        self.last = now;
        self.tip = None;
        if !self.taking_input() {
            self.prev_buttons = i.buttons;
            return sounds;
        }
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let ox = Self::ox(vw);
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        let inside = |[x0, y0, x1, y1]: [f32; 4]| m.0 >= x0 && m.0 < x1 && m.1 >= y0 && m.1 < y1;
        let press = i.buttons & !self.prev_buttons & 3 != 0;
        let release = self.prev_buttons & !i.buttons & 3 != 0;
        self.prev_buttons = i.buttons;
        let area = [ox + AREA[0], AREA[1], ox + AREA[2], AREA[3]];
        let in_area = inside(area);
        // scroll area: the wheel (100 per notch) while the mouse is over it
        self.scroll.max = (ROW * self.rows.len() as f32 - (AREA[3] - AREA[1])).max(0.0);
        if in_area && i.wheel != 0.0 && !crate::click::held() {
            // (not while a press on a clickable is held, as stable's scroll areas)
            if self.scroll.vel * i.wheel > 0.0 {
                self.scroll.vel = 0.0
            }
            let to = self.scroll.target() - 100.0 * i.wheel;
            self.scroll.go(to, 0.0);
        }
        let thumb = self.thumb_rect(ox);
        let pressed = if press { i.buttons } else { 0 };
        self.drag.update(
            &mut self.scroll,
            i.buttons,
            pressed,
            m,
            in_area,
            false,
            area,
            thumb,
            dt,
        );
        if self.drag.grab.is_none() {
            self.scroll.step(dt)
        }
        self.thumb_hov =
            thumb.is_some_and(|(x, y, th)| m.0 >= x && m.0 < x + 6.0 && m.1 >= y && m.1 < y + th);
        let shown = thumb.is_some()
            && (in_area || self.scroll.vel.abs() > 0.01 || self.drag.grab.is_some());
        if shown != self.thumb.0 {
            self.thumb = (shown, now, self.thumb_alpha(now))
        }
        // hovers: the option buttons ("click-short"), row boxes (white), row buttons (tooltips)
        for k in 0..2 {
            let (x, y) = self.opt_xy(k, vw, now);
            let on = inside([x, y, x + 460.0, y + 40.0]);
            if on != self.opt_hover[k].0 {
                self.opt_hover[k] = (on, now);
                if on {
                    sounds.push("click-short")
                }
            }
        }
        let name_box = [
            ox + ROW_X,
            35.0,
            ox + ROW_X + BOX_W,
            35.0 + self.name_h(h as f32),
        ];
        let title_box = |s: &Self, k: usize| {
            let y = s.row_y(k);
            [ox + ROW_X, y, ox + ROW_X + BOX_W, y + 15.0]
        };
        let button_box = |s: &Self, k: usize, b: usize| {
            let (_, bx, bw, ..) = BUTTONS[b];
            let y = s.row_y(k) + 2.0;
            [ox + ROW_X + bx, y, ox + ROW_X + bx + bw, y + 11.0]
        };
        let mut on_button = None;
        for k in 0..self.rows.len() {
            self.rows[k].hover = in_area && inside(title_box(self, k));
            if let Some(b) = (0..5).find(|&b| in_area && inside(button_box(self, k, b))) {
                on_button = Some((k, b));
                if b > 0 {
                    self.tip = Some(self.l(TIPS[b]))
                }
            }
        }
        let on_opt = (0..2).find(|&k| self.opt_hover[k].0);
        let on_title = (0..self.rows.len()).find(|&k| self.rows[k].hover);
        if press {
            // a focused box loses focus to a click outside it, keeping its text
            if let Some(f) = self.focus {
                let rect = match f {
                    Focus::Name => name_box,
                    Focus::Row(k) => title_box(self, k),
                };
                if !inside(rect) {
                    self.focus_lost(f, true, &mut sounds)
                }
            }
            // row buttons click on the press (on top of the row box); option buttons and the boxes on the release
            if let Some((k, b)) = on_button {
                match BUTTONS[b].5 {
                    None => {
                        let on = !self.rows[k].renaming;
                        self.set_renaming(k, on)
                    }
                    Some(add) => self.add_del(k, add, b == 1 || b == 3),
                }
            } else {
                self.pressed = on_opt
                    .map(Press::Opt)
                    .or(on_title.map(Press::Title))
                    .or(inside(name_box).then_some(Press::Name))
                    .map(|p| (p, m));
                if self.pressed.is_some() {
                    crate::click::landed()
                }
            }
        }
        if release {
            if let Some((p, at)) = self
                .pressed
                .take()
                .filter(|&(_, at)| (at.0 - m.0).hypot(at.1 - m.1) < 10.0)
            {
                let _ = at;
                match p {
                    Press::Opt(k) if on_opt == Some(k) => self.pick(now, k, &mut sounds),
                    Press::Title(k) if on_title == Some(k) => {
                        self.rows[k].selected = true;
                        self.change_selection(k);
                    }
                    Press::Name if inside(name_box) => self.focus_got(Focus::Name, now),
                    _ => {}
                }
            }
        }
        sounds.append(&mut self.out);
        if !self.taking_input() {
            return sounds;
        }
        // typing goes to the focused box; Enter / Esc end its editing. Otherwise Enter / Esc close the dialog and 1 / 2 pick an option.
        if let Some(f) = self.focus {
            let text = match f {
                Focus::Name => &mut self.name,
                Focus::Row(k) => &mut self.rows[k].edit,
            };
            sounds.extend(self.edit.apply(text, i.edits, true, 0));
            // stable cuts names to 25 characters (the caret goes to the end)
            if text.chars().count() > 25 {
                *text = text.chars().take(25).collect()
            }
            if i.enter {
                self.focus_lost(f, true, &mut sounds)
            } else if i.escape {
                self.focus_lost(f, false, &mut sounds)
            }
        } else if i.enter || i.escape {
            self.close(now, None, &mut sounds);
        } else if let Some(d) = i.digit.filter(|&d| (1..=2).contains(&d)) {
            self.pick(now, d - 1, &mut sounds);
        }
        sounds
    }

    fn pick(&mut self, now: f64, k: usize, sounds: &mut Vec<&'static str>) {
        sounds.push("!click-short-confirm");
        self.flash[k] = now;
        if k == 0 {
            self.delete_pressed()
        }
        let reopen = std::mem::take(&mut self.reopen_after_close);
        self.close(now, Some(k), sounds);
        if reopen {
            self.reopen(now)
        }
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        if !self.open {
            return;
        }
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let vw = w / r;
        let ox = Self::ox(vw);
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        if let Some(t) = self.prev {
            cv.rect(
                0.0,
                0.0,
                w,
                h,
                [0.0; 3],
                240.0 / 255.0 * (1.0 - prog(now, t, 120.0)),
                false,
            )
        }
        let closed = self.closed;
        let close_k = |clicked: Option<usize>| {
            closed.map_or(1.0, |(t, c)| {
                1.0 - prog(
                    now,
                    t,
                    if clicked.is_some() && clicked == c {
                        600.0
                    } else {
                        120.0
                    },
                )
            })
        };
        let a = prog(now, self.at, 300.0) * close_k(None);
        cv.rect(0.0, 0.0, w, h, [0.0; 3], 240.0 / 255.0 * a, false);
        let title = self.l("CollectionDialog_Collection");
        if let Some(t) = self.texts.img(&title, 24.0, 0, true, h) {
            put(cv, &t, (2.0, 2.0), (0.0, 0.0), [255; 3], a)
        }
        // the name box
        let nh = self.name_h(h);
        let focused = self.focus == Some(Focus::Name);
        let (bg_a, border) = if focused {
            (200.0, [255; 3])
        } else {
            (80.0, [180; 3])
        };
        boxed(
            cv,
            [ox + ROW_X, 35.0, BOX_W, nh],
            [50; 3],
            bg_a / 255.0 * a,
            border,
            2.0,
            a,
            r,
        );
        // text boxes for a touch screen's keyboard: the name box, and a collection's title box while it is being renamed
        if closed.is_none() {
            crate::text_edit::text_box(
                [ox + ROW_X, 35.0, ox + ROW_X + BOX_W, 35.0 + nh],
                r,
                &self.name,
                false,
            );
            if let Some(Focus::Row(k)) = self.focus {
                let y = self.row_y(k);
                crate::text_edit::text_box(
                    [ox + ROW_X, y, ox + ROW_X + BOX_W, y + 15.0],
                    r,
                    &self.rows[k].edit,
                    false,
                )
            }
        }
        let name = self.name.clone();
        if let Some(t) = self.texts.img(&name, 15.0, 1, false, h) {
            put(cv, &t, (ox + ROW_X, 35.0), (0.0, 0.0), [255; 3], a)
        }
        if focused && !name.is_empty() {
            let pre = self.edit.before_caret(&name).to_string();
            self.cursor(cv, &pre, 15.0, (ox + ROW_X, 35.0), now, a)
        }
        // options
        for k in 0..2 {
            let ka = ease_out(prog(now, self.at + 60.0 * k as f64, 800.0)) * close_k(Some(k));
            if ka <= 0.0 {
                continue;
            }
            let (x, y) = self.opt_xy(k, vw, now);
            let (label, colour) = if k == 0 {
                (self.l("CollectionDialog_DeleteCollection"), RED)
            } else {
                (self.l("General_Close"), GRAY)
            };
            if let Some(caps) = &self.caps {
                draw_button(
                    cv,
                    caps,
                    x,
                    y,
                    button_tint(colour, self.opt_hover[k], self.flash[k], now),
                    ka,
                    r,
                )
            }
            if let Some(t) = self.texts.img(
                &format!("{}. {label}", k + 1),
                14.0 * 40.0 / 18.0,
                3,
                true,
                h,
            ) {
                put(cv, &t, (x + 230.0, y + 20.0), (0.5, 0.5), [255; 3], ka)
            }
        }
        // the scroll area's rows (gone with the dialog the moment it closes)
        if self.closed.is_none() {
            let from = cv.cmds.len();
            for k in 0..self.rows.len() {
                let y = self.row_y(k);
                if y + ROW < AREA[1] || y > AREA[3] {
                    continue;
                }
                let has = self.contains(k);
                let row = &self.rows[k];
                let tint = if row.hover { [255; 3] } else { [200; 3] };
                let renaming = self.focus == Some(Focus::Row(k));
                let (bg, bg_a) = if renaming {
                    ([50; 3], 200.0 / 255.0)
                } else if row.greyed {
                    ([50; 3], 80.0 / 255.0)
                } else {
                    ([0; 3], 1.0)
                };
                let border = if row.renaming {
                    YELLOW
                } else if has {
                    YELLOW_GREEN
                } else {
                    [255; 3]
                };
                boxed(
                    cv,
                    [ox + ROW_X, y, BOX_W, 15.0],
                    bg,
                    bg_a,
                    mul(border, tint),
                    1.0,
                    1.0,
                    r,
                );
                let text = if row.renaming {
                    row.edit.clone()
                } else {
                    let n: String = if row.name.chars().count() > 40 {
                        row.name.chars().take(40).collect::<String>() + "..."
                    } else {
                        row.name.clone()
                    };
                    format!("{n} ({})", row.count)
                };
                let bold = row.selected;
                if let Some(t) = self.texts.img(&text, 12.0, bold as u8, false, h) {
                    put(cv, &t, (ox + ROW_X, y), (0.0, 0.0), tint, 1.0)
                }
                if renaming && !text.is_empty() {
                    let pre = self.edit.before_caret(&text).to_string();
                    self.cursor(cv, &pre, 12.0, (ox + ROW_X, y), now, 1.0)
                }
                for (b, &(label, bx, bw, bg, bc, adds)) in BUTTONS.iter().enumerate() {
                    let t = match adds {
                        Some(add) if add == has => [150; 3],
                        _ => [255; 3],
                    };
                    let (x, by) = (ox + ROW_X + bx, y + 2.0);
                    boxed(
                        cv,
                        [x, by, bw, 11.0],
                        mul(bg, t),
                        1.0,
                        mul(bc, t),
                        2.0,
                        1.0,
                        r,
                    );
                    let label = if b == 0 {
                        self.l(label)
                    } else {
                        label.to_string()
                    };
                    if let Some(i) = self.texts.img(&label, 10.0, 0, false, h) {
                        put(cv, &i, (x + bw / 2.0, by), (0.5, 0.0), t, 1.0)
                    }
                }
            }
            crate::keybinds::clip_y(&mut cv.cmds[from..], AREA[1] * r, AREA[3] * r);
            if let (Some((x, y, th)), ta) = (self.thumb_rect(ox), self.thumb_alpha(now)) {
                let c = if self.thumb_hov {
                    YELLOW_GREEN
                } else {
                    [255; 3]
                };
                cv.cmds.push(crate::extras::nxui::thumb(
                    [x * r, y * r, (x + 6.0) * r, (y + th) * r],
                    r,
                    c.map(f32::from),
                    ta,
                ));
            }
        }
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }

    /// The cursor (not drawn for an empty box: stable hides it at the length limit, 0 here).
    fn cursor(
        &mut self,
        cv: &mut Canvas,
        text: &str,
        size: f32,
        pos: (f32, f32),
        now: f64,
        a: f32,
    ) {
        text_cursor(cv, &mut self.texts, text, size, pos, self.focus_at, now, a)
    }
}

/// pTextBox's cursor: a white bar 1.25 wide and size × 0.9375 high after `text` (the text before the caret), 2 below the box's top,
/// fading 1 → 0.4 each second since the box got the focus (`focus_at`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn text_cursor(
    cv: &mut Canvas,
    texts: &mut Texts,
    text: &str,
    size: f32,
    pos: (f32, f32),
    focus_at: f64,
    now: f64,
    a: f32,
) {
    cursor_bar(cv, texts, text, size, pos, cursor_blink(focus_at, now) * a)
}

/// The focused cursor's alpha: 1 → 0.4 each second since the focus.
pub(crate) fn cursor_blink(focus_at: f64, now: f64) -> f32 {
    1.0 - 0.6 * ease_out((((now - focus_at) % 1000.0) / 1000.0) as f32)
}

/// The cursor bar after `text` at an alpha.
pub(crate) fn cursor_bar(
    cv: &mut Canvas,
    texts: &mut Texts,
    text: &str,
    size: f32,
    (x, y): (f32, f32),
    a: f32,
) {
    let r = cv.h as f32 / 480.0;
    let tw = if text.is_empty() {
        0.0
    } else {
        texts.width(text, size, 1, cv.h as f32)
    };
    let cx = x + (tw - 3.0).max(0.0);
    cv.rect(
        cx * r,
        (y + 2.0) * r,
        (cx + 1.25) * r,
        (y + 2.0 + size * 0.9375) * r,
        [255.0; 3],
        a,
        false,
    );
}

fn mul(a: [u8; 3], b: [u8; 3]) -> [u8; 3] {
    std::array::from_fn(|i| (a[i] as u16 * b[i] as u16 / 255) as u8)
}

/// A pText box (virtual x, y, width, height): background, then a border `width`·H/768 px thick inside it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn boxed(
    cv: &mut Canvas,
    [x, y, bw, bh]: [f32; 4],
    bg: [u8; 3],
    bg_a: f32,
    border: [u8; 3],
    width: f32,
    a: f32,
    r: f32,
) {
    cv.rect(
        x * r,
        y * r,
        (x + bw) * r,
        (y + bh) * r,
        bg.map(f32::from),
        bg_a * a,
        false,
    );
    let t = width * 480.0 / 768.0;
    let bc = border.map(f32::from);
    for (x0, y0, x1, y1) in [
        (x, y, x + bw, y + t),
        (x, y + bh - t, x + bw, y + bh),
        (x, y + t, x + t, y + bh - t),
        (x + bw - t, y + t, x + bw, y + bh - t),
    ] {
        cv.rect(x0 * r, y0 * r, x1 * r, y1 * r, bc, a, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_edit::Key;

    fn dlg() -> CollectionDialog {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: false,
        };
        let mut d = CollectionDialog::new(&skin, &[]);
        let target = Target {
            md5: "m1".into(),
            set: vec!["m1".into(), "m2".into()],
            title: "A - T [V]".into(),
            set_title: "A - T".into(),
        };
        d.show(
            0.0,
            vec![
                ("b".into(), vec!["m1".into(), "gone".into()]),
                ("d".into(), vec![]),
            ],
            ["m1", "m2"].map(String::from).into_iter().collect(),
            target,
            &[("CollectionSprites_Removed", "Removed {0} from '{1}'.")]
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .into_iter()
                .collect(),
        );
        d
    }
    const NONE: In = In {
        mouse: (-100.0, -100.0),
        buttons: 0,
        wheel: 0.0,
        edits: &[],
        enter: false,
        escape: false,
        digit: None,
    };

    #[test]
    fn rows_names_and_buttons() {
        let mut d = dlg();
        let size = (640, 480);
        // counts only installed maps
        assert_eq!(
            d.rows
                .iter()
                .map(|r| (r.name.as_str(), r.count))
                .collect::<Vec<_>>(),
            [("b", 1), ("d", 0)]
        );
        // a new collection from the name box: click (release) focuses and empties it, Enter makes it, sorted into the data, last in the list
        let at = ((ROW_X + 10.0), 40.0);
        d.update(
            1000.0,
            &In {
                mouse: at,
                buttons: 1,
                ..NONE
            },
            size,
        );
        d.update(1016.0, &In { mouse: at, ..NONE }, size);
        assert!(d.focus == Some(Focus::Name) && d.name.is_empty());
        d.update(
            1032.0,
            &In {
                edits: &[Edit::typed("c")],
                ..NONE
            },
            size,
        );
        d.update(
            1048.0,
            &In {
                enter: true,
                ..NONE
            },
            size,
        );
        assert_eq!(
            d.collections
                .iter()
                .map(|c| c.0.as_str())
                .collect::<Vec<_>>(),
            ["b", "c", "d"]
        );
        assert_eq!(d.rows.last().unwrap().name, "c");
        // "+" on row "d" (y 60 + 17) adds the map; "-Set" on "b" removes both of the folder's maps it holds
        let plus = (ROW_X + 360.0 + 5.0, AREA[1] + ROW + 5.0);
        d.update(
            1064.0,
            &In {
                mouse: plus,
                buttons: 1,
                ..NONE
            },
            size,
        );
        assert_eq!(
            (d.rows[1].count, d.collections[2].1.clone()),
            (1, vec!["m1".to_string()])
        );
        let minus_set = (ROW_X + 385.0 + 5.0, AREA[1] + 5.0);
        d.update(
            1080.0,
            &In {
                mouse: minus_set,
                ..NONE
            },
            size,
        );
        d.update(
            1096.0,
            &In {
                mouse: minus_set,
                buttons: 1,
                ..NONE
            },
            size,
        );
        assert_eq!(
            (d.rows[0].count, d.collections[0].1.clone()),
            (0, vec!["gone".to_string()])
        );
        assert!(d
            .take_events()
            .iter()
            .any(|e| matches!(e, Event::Notice(t) if t.contains("A - T"))));
        // Rename on "b": type a name, Esc keeps it (re-sorted under its new name), and the row becomes the current one
        let rename = (ROW_X + 280.0 + 5.0, AREA[1] + 5.0);
        d.update(
            1112.0,
            &In {
                mouse: rename,
                ..NONE
            },
            size,
        );
        d.update(
            1128.0,
            &In {
                mouse: rename,
                buttons: 1,
                ..NONE
            },
            size,
        );
        assert_eq!(d.focus, Some(Focus::Row(0)));
        d.update(
            1144.0,
            &In {
                edits: &[Edit::key(Key::Back), Edit::typed("z")],
                ..NONE
            },
            size,
        );
        d.update(
            1160.0,
            &In {
                escape: true,
                ..NONE
            },
            size,
        );
        assert_eq!(
            (d.rows[0].name.as_str(), d.current.as_deref()),
            ("z", Some("z"))
        );
        assert_eq!(
            d.collections
                .iter()
                .map(|c| c.0.as_str())
                .collect::<Vec<_>>(),
            ["c", "d", "z"]
        );
        // option 1 with a selection asks to delete it and closes
        d.update(
            1176.0,
            &In {
                digit: Some(1),
                ..NONE
            },
            size,
        );
        let ev = d.take_events();
        assert!(
            ev.contains(&Event::AskDelete("z".into()))
                && ev.contains(&Event::Closed)
                && !d.taking_input()
        );
    }

    #[test]
    fn dragging_scrolls_the_list() {
        let mut d = dlg();
        d.collections = (0..30).map(|i| (format!("c{i:02}"), vec![])).collect();
        d.reopen(0.0);
        let size = (640, 480);
        let at = |y: f32, b: i32| In {
            mouse: (ROW_X + 50.0, y),
            buttons: b,
            ..NONE
        };
        d.update(1000.0, &at(200.0, 0), size);
        // 30 rows: 510 high, 260 to scroll; the drag starts at the first move, so pulling up from 190 to 140 scrolls 50 and clicks nothing
        d.update(1016.0, &at(200.0, 1), size);
        d.update(1032.0, &at(190.0, 1), size);
        d.update(1048.0, &at(140.0, 1), size);
        assert_eq!((d.scroll.max, d.scroll.pos), (260.0, 50.0));
        d.update(1064.0, &at(140.0, 0), size);
        assert!(d.rows.iter().all(|r| !r.selected) && d.thumb.0);
    }

    #[test]
    fn delete_without_a_selection_reopens() {
        let mut d = dlg();
        d.update(
            1000.0,
            &In {
                digit: Some(1),
                ..NONE
            },
            (640, 480),
        );
        let ev = d.take_events();
        assert!(
            matches!(&ev[0], Event::Notice(t) if t == "CollectionDialog_SelectACollectionFirst")
        );
        assert!(ev.contains(&Event::Closed) && d.taking_input());
    }
}
