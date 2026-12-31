//! The main menu's "Jump To" window (music controls' list button, J / F6): a dialog listing the library's songs, one row per set, to
//! pick the menu music from.
//! Look (640×480 units, `vw` = window width / ratio): the dialog backdrop (0,0,0,240) and its "Jump To..." title (24 at (2, 2)); a
//! "Collections:" label (20 at (10, 30), (254,220,97)) over a collection dropdown (All + every collection, (10, 55), 140 wide); a search
//! box at the top right (20, right-aligned 30 from the right edge at y 50, its search icon 22 at 10 from the edge, "Type to search!"
//! when empty, 20 characters); white 1-high lines at y 79 and 440, `vw` − 20 wide from x 10; between them a scroll area (10, 80,
//! `vw` − 20 × 360) with a row 30 high per song: text 20 at (0, 5), over an additive box `vw` − 30 wide, (50,50,50) at alpha 0.01.
//! The backdrop, title, label, lines and search box fade in over 300 ms; the rows and dropdown appear at once. Closing: they fade out
//! over 120 ms, the rows and dropdown go at once.
//! Rows: the library filtered by the collection and by the search (case-insensitive, in "Artist - Title"), sorted by file name,
//! one per folder, then by last played (newest first); at most 250. The current song's row is highlighted (alpha 0.6, CornflowerBlue,
//! 100 ms) and scrolled to; the others fade back (0.001, white, 20 ms). Hovering a row lights it (0.6, 100 ms), leaving fades it
//! (0.001, 20 ms; the current row too). Clicking a row (on release) plays it; clicking the current row again closes the window. Up /
//! Down step through the rows. Enter / Esc close. While open, the menu's random picks come from the rows. A search re-lists 300 ms
//! after the last change (at once when emptied from one character).
use crate::dialog::prog;
use crate::dialog::{button_caps, button_tint, draw_button_sized};
use crate::draw::{Canvas, Cmd};
use crate::options::{Drag, Scroll};
use crate::skinned::Sp;
use crate::text_edit::{Edit, TextEdit};
use crate::widgets::{put, Dropdown, Texts};
use osm_assets::{Resources, SkinLookup};
use std::path::PathBuf;

const ROW: f32 = 30.0;
const TOP: f32 = 80.0;
const VIEW: f32 = 360.0;
const MAX_ROWS: usize = 250;
const CORNFLOWER: [f32; 3] = [100.0, 149.0, 237.0];
const YELLOW_GREEN: [u8; 3] = [154, 205, 50];

/// A library map (one per difficulty, in the menu's list order).
#[derive(Clone, Debug, Default)]
pub struct Map {
    /// "Artist - Title" (searched and sorted on) and the shown title ("ArtistUnicode - TitleUnicode" with ShowUnicode)
    pub sort_title: String,
    pub title: String,
    pub folder: PathBuf,
    pub file: String,
    pub md5: String,
    /// .NET ticks, 0 = never
    pub last_played: i64,
}

/// What the menu should do.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// The user picked this map: it becomes the current one; `play`: start its music (stable's random-song call, then the map goes on the
    /// history stack), else it was the confirming click on the current row.
    Select { map: usize, play: bool },
    /// The window closed (`selected`: a map was selected in it, so the music isn't held as user-stopped any more).
    Closed { selected: bool },
    /// The picker's reset button: no pick any more.
    Reset,
}

/// One frame of input: mouse in window px, buttons held, wheel notches (+ = up), typing, keys pressed this frame.
pub struct In<'a> {
    pub mouse: (f32, f32),
    pub buttons: i32,
    pub wheel: f32,
    pub edits: &'a [Edit],
    pub up: bool,
    pub down: bool,
    pub enter: bool,
    pub escape: bool,
}

/// A linear transform from the value it had when it started.
#[derive(Clone, Copy)]
struct Tween<T> {
    from: T,
    to: T,
    t0: f64,
    ms: f64,
}

/// Progress through a tween (a 0 ms one is done).
fn k(now: f64, t0: f64, ms: f64) -> f32 {
    if ms > 0.0 {
        prog(now, t0, ms)
    } else {
        1.0
    }
}

impl Tween<f32> {
    fn at(&self, now: f64) -> f32 {
        self.from + (self.to - self.from) * k(now, self.t0, self.ms)
    }
    fn go(&mut self, to: f32, ms: f64, now: f64) {
        *self = Tween {
            from: self.at(now),
            to,
            t0: now,
            ms,
        }
    }
}

impl Tween<[f32; 3]> {
    fn at(&self, now: f64) -> [f32; 3] {
        let k = k(now, self.t0, self.ms);
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * k)
    }
    fn go(&mut self, to: [f32; 3], ms: f64, now: f64) {
        *self = Tween {
            from: self.at(now),
            to,
            t0: now,
            ms,
        }
    }
}

struct Item {
    map: usize,
    alpha: Tween<f32>,
    colour: Tween<[f32; 3]>,
    hover: bool,
}

pub struct JumpTo {
    texts: Texts,
    loc: std::collections::HashMap<String, String>,
    /// opened at; closed at
    at: f64,
    closed: Option<f64>,
    open: bool,
    maps: Vec<Map>,
    collections: Vec<(String, Vec<String>)>,
    items: Vec<Item>,
    /// the content height the scroll area was given (0 when a short list was "fitted")
    content: f32,
    selected: Option<usize>,
    confirmed: bool,
    search: String,
    edit: TextEdit,
    relist_at: Option<f64>,
    dd: Dropdown,
    scroll: Scroll,
    drag: Drag,
    thumb: (bool, f64, f32),
    thumb_hov: bool,
    /// row under a press waiting for its release, and the press point (virtual)
    pressed: Option<(usize, (f32, f32))>,
    prev_buttons: i32,
    vw: f32,
    last: f64,
    events: Vec<Event>,
    /// osmium's own use of the window as a picker (the intro track): the picked row stays lit when the mouse leaves it, and a row that
    /// stops being the pick always loses its colour (the Jump To window itself, like stable's, leaves an unlit one blue for its next hover)
    pub picker: bool,
    /// the picker's reset button (beside the collection dropdown): its sprites, label, hover (on, since), click flash, press held on it
    caps: Option<(Sp, Sp, Sp)>,
    pub reset_label: String,
    reset: ((bool, f64), f64, bool),
}

/// The picker's reset button: 90 x 26, 10 right of the collection dropdown, its middle level with the dropdown's header.
const RESET: [f32; 4] = [162.0, 49.5, 90.0, 26.0];
const RESET_COLOUR: [u8; 3] = [34, 153, 187];

impl JumpTo {
    pub fn new(res: &[&Resources]) -> Self {
        Self {
            texts: Texts::new(res),
            loc: Default::default(),
            at: 0.0,
            closed: None,
            open: false,
            maps: vec![],
            collections: vec![],
            items: vec![],
            content: 0.0,
            selected: None,
            confirmed: false,
            search: String::new(),
            edit: TextEdit::default(),
            relist_at: None,
            dd: Dropdown::new((10.0, 55.0), 140.0),
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            drag: Drag::default(),
            thumb: (false, f64::MIN, 0.0),
            thumb_hov: false,
            pressed: None,
            prev_buttons: 0,
            vw: 640.0,
            last: f64::NAN,
            events: vec![],
            picker: false,
            caps: None,
            reset_label: String::new(),
            reset: ((false, f64::MIN), f64::MIN, false),
        }
    }
    pub fn reskin(&mut self, skin: &SkinLookup) {
        self.caps = button_caps(skin)
    }

    fn l(&self, k: &str) -> String {
        self.loc.get(k).cloned().unwrap_or_else(|| k.to_string())
    }

    /// Opens on the library (`maps`, the menu's list) and `collections` (collection.db order); `current`: the playing map.
    pub fn show(
        &mut self,
        now: f64,
        maps: Vec<Map>,
        collections: Vec<(String, Vec<String>)>,
        current: Option<usize>,
        vw: f32,
        loc: &std::collections::HashMap<String, String>,
    ) {
        (self.maps, self.collections, self.loc, self.vw) = (maps, collections, loc.clone(), vw);
        (
            self.at,
            self.closed,
            self.open,
            self.confirmed,
            self.pressed,
            self.last,
        ) = (now, None, true, false, None, now);
        (self.search, self.relist_at) = (String::new(), None);
        self.dd = Dropdown::new((10.0, 55.0), 140.0);
        self.dd.opts = std::iter::once(("All".to_string(), 0))
            .chain(
                self.collections
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (c.0.clone(), i as i32 + 1)),
            )
            .collect();
        self.dd.select(0);
        self.scroll = Scroll {
            pos: 0.0,
            vel: 0.0,
            decay: -0.98,
            max: 0.0,
        };
        self.selected = current;
        self.layout(now, current);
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
    /// The listed maps: while open, the menu's random picks come from these (stable's play pool), in row order.
    pub fn pool(&self) -> Vec<usize> {
        if self.taking_input() {
            self.items.iter().map(|i| i.map).collect()
        } else {
            vec![]
        }
    }

    /// Closes it (Enter, Esc, J, its music-control button, a confirming click).
    pub fn close(&mut self, now: f64) {
        if !self.taking_input() {
            return;
        }
        self.closed = Some(now);
        self.events.push(Event::Closed {
            selected: self.selected.is_some(),
        });
    }

    /// The rows for the current collection and search: one per folder (file-name order), newest played first.
    fn rows(&self) -> Vec<usize> {
        let q = self.search.to_lowercase();
        let coll = self
            .dd
            .selected
            .filter(|&v| v > 0)
            .and_then(|v| self.collections.get(v as usize - 1));
        let mut list: Vec<usize> = (0..self.maps.len())
            .filter(|&i| coll.is_none_or(|c| c.1.contains(&self.maps[i].md5)))
            .filter(|&i| q.is_empty() || self.maps[i].sort_title.to_lowercase().contains(&q))
            .collect();
        if list.is_empty() {
            return list;
        }
        let maps = &self.maps;
        osm_beatmap::net_sort::sort(
            &mut list,
            |&a, &b| crate::select::cmp_text(&maps[a].file, &maps[b].file),
            osm_beatmap::net_sort::Kind::Comparable,
        );
        list.dedup_by(|b, a| maps[*a].folder == maps[*b].folder);
        osm_beatmap::net_sort::sort(
            &mut list,
            |&a, &b| maps[b].last_played.cmp(&maps[a].last_played),
            osm_beatmap::net_sort::Kind::Comparer,
        );
        list
    }

    fn layout(&mut self, now: f64, current: Option<usize>) {
        self.items = self
            .rows()
            .into_iter()
            .take(MAX_ROWS)
            .map(|map| Item {
                map,
                alpha: Tween {
                    from: 0.01,
                    to: 0.01,
                    t0: now,
                    ms: 0.0,
                },
                colour: Tween {
                    from: [50.0; 3],
                    to: [50.0; 3],
                    t0: now,
                    ms: 0.0,
                },
                hover: false,
            })
            .collect();
        self.content = ROW * self.items.len() as f32;
        self.pressed = None;
        self.update_selected(now, false, true, current);
    }

    fn folder(&self, map: Option<usize>) -> Option<&PathBuf> {
        map.and_then(|m| self.maps.get(m)).map(|m| &m.folder)
    }

    /// Follows the current map (`user`: the user picked `selected`, which becomes current; `first`: a new list).
    fn update_selected(&mut self, now: f64, user: bool, first: bool, current: Option<usize>) {
        if current != self.selected || user || first {
            if (!user && current.is_some()) || (user && self.selected.is_none()) {
                self.selected = current
            }
            let sel = self.folder(self.selected).cloned();
            let n = self.items.len();
            for k in 0..n {
                if sel
                    .as_ref()
                    .is_some_and(|f| *f == self.maps[self.items[k].map].folder)
                {
                    self.items[k].alpha.go(0.6, 100.0, now);
                    self.items[k].colour.go(CORNFLOWER, 100.0, now);
                    if !user {
                        // a short list is "fitted": no scrolling at all
                        if n <= 12 {
                            self.content = 0.0;
                            continue;
                        }
                        self.scroll.max = (self.content - VIEW).max(0.0);
                        self.set_scroll((self.content - VIEW).min(k as f32 * ROW));
                    }
                } else if self.picker || self.items[k].alpha.at(now) > 0.001 {
                    self.items[k].alpha.go(0.001, 20.0, now);
                    self.items[k].colour.go([255.0; 3], 20.0, now);
                }
            }
        }
        if user {
            if let Some(map) = self.selected {
                self.events.push(Event::Select {
                    map,
                    play: !self.confirmed,
                })
            }
        }
    }

    fn set_scroll(&mut self, pos: f32) {
        (self.scroll.pos, self.scroll.vel) = (pos.clamp(0.0, self.scroll.max), 0.0)
    }

    /// Up / Down: the next row from the selected one, scrolling 10 rows ahead down / 1 row up when it is out of view.
    fn step(&mut self, now: f64, forward: bool, current: Option<usize>) {
        let sel = self.folder(self.selected).cloned();
        let Some(k) = self
            .items
            .iter()
            .position(|it| sel.as_ref().is_none_or(|f| *f == self.maps[it.map].folder))
        else {
            return;
        };
        let to = k as isize + if forward { 1 } else { -1 };
        if to < 0 || to >= self.items.len() as isize {
            return;
        }
        self.selected = Some(self.items[to as usize].map);
        self.update_selected(now, true, false, current);
        let (old_y, y) = (k as f32 * ROW, self.scroll.pos);
        if if forward {
            y + 300.0 <= old_y
        } else {
            y >= old_y
        } {
            let ahead = if forward { 10.0 } else { 1.0 };
            self.set_scroll(ROW * (k as f32 - ahead));
        }
    }

    fn thumb_rect(&self) -> Option<(f32, f32, f32)> {
        if self.scroll.max <= 0.0 {
            return None;
        }
        let th = (VIEW / (self.scroll.max + VIEW) * VIEW - 4.0).max(14.0);
        Some((
            self.vw - 10.0 - 8.0,
            TOP + 2.0
                + self.scroll.pos.clamp(0.0, self.scroll.max) / self.scroll.max * (VIEW - th - 4.0),
            th,
        ))
    }
    fn thumb_alpha(&self, now: f64) -> f32 {
        let (on, t, a0) = self.thumb;
        a0 + (if on { 1.0 } else { 0.0 } - a0) * prog(now, t, 50.0)
    }

    /// One frame; `current`: the menu's current map. Returns the sounds to play.
    pub fn update(
        &mut self,
        now: f64,
        i: &In,
        current: Option<usize>,
        (w, h): (usize, usize),
    ) -> Vec<&'static str> {
        let mut sounds = vec![];
        if self.closed.is_some_and(|t| now - t >= 120.0) {
            self.open = false
        }
        if !self.taking_input() {
            self.prev_buttons = i.buttons;
            return sounds;
        }
        let r = h as f32 / 480.0;
        self.vw = w as f32 / r;
        self.update_selected(now, false, false, current);
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        let press = i.buttons & !self.prev_buttons & 3 != 0;
        let release = self.prev_buttons & !i.buttons & 3 != 0;
        self.prev_buttons = i.buttons;
        // the collection dropdown (its own layer, over the rows)
        let (picked, dd_took) = self.dd.update(now, m, press, &mut sounds);
        if picked.is_some() {
            self.layout(now, current)
        }
        // the picker's reset button: clicks on release, like every button
        let on_reset = self.picker
            && !self.dd.is_open()
            && m.0 >= RESET[0]
            && m.0 < RESET[0] + RESET[2]
            && m.1 >= RESET[1]
            && m.1 < RESET[1] + RESET[3];
        if on_reset != self.reset.0 .0 {
            self.reset.0 = (on_reset, now)
        }
        if press && !dd_took && on_reset {
            self.reset.2 = true;
            crate::click::landed()
        }
        if release && std::mem::take(&mut self.reset.2) && on_reset {
            self.reset.1 = now;
            sounds.push("click-short");
            (self.selected, self.confirmed) = (None, false);
            self.update_selected(now, false, true, None);
            self.events.push(Event::Reset);
            return sounds;
        }
        let area = [10.0, TOP, self.vw - 10.0, TOP + VIEW];
        let in_area = !self.dd.is_open()
            && m.0 >= area[0]
            && m.0 < area[2]
            && m.1 >= area[1]
            && m.1 < area[3];
        self.scroll.max = (self.content - VIEW).max(0.0);
        if in_area && i.wheel != 0.0 && !crate::click::held() {
            // (not while a press on a clickable is held, as stable's scroll areas)
            if self.scroll.vel * i.wheel > 0.0 {
                self.scroll.vel = 0.0
            }
            let to = self.scroll.target() - 100.0 * i.wheel;
            self.scroll.go(to, 0.0);
        }
        let thumb = self.thumb_rect();
        let dt = (now - self.last).clamp(0.0, 100.0) as f32;
        self.last = now;
        self.drag.update(
            &mut self.scroll,
            i.buttons,
            if press && !dd_took { i.buttons } else { 0 },
            m,
            in_area,
            dd_took,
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
        // row hover: lights up (0.6, 100 ms), leaving fades it (0.001, 20 ms)
        let row_w = self.vw - 30.0;
        let under = (in_area && m.0 < 10.0 + row_w)
            .then(|| ((m.1 - TOP + self.scroll.pos) / ROW).floor())
            .filter(|&k| k >= 0.0)
            .map(|k| k as usize)
            .filter(|&k| k < self.items.len());
        for k in 0..self.items.len() {
            let on = under == Some(k);
            if on != self.items[k].hover {
                self.items[k].hover = on;
                let picked = self.picker
                    && self.folder(self.selected) == Some(&self.maps[self.items[k].map].folder);
                if on {
                    self.items[k].alpha.go(0.6, 100.0, now)
                } else if !picked {
                    self.items[k].alpha.go(0.001, 20.0, now)
                }
            }
        }
        if press && !dd_took {
            self.pressed = under.map(|k| (k, m));
            if under.is_some() {
                crate::click::landed()
            }
        }
        if release {
            if let Some((k, at)) = self
                .pressed
                .take()
                .filter(|&(k, at)| under == Some(k) && (at.0 - m.0).hypot(at.1 - m.1) < 10.0)
            {
                let _ = at;
                let map = self.items[k].map;
                if self.folder(self.selected) == Some(&self.maps[map].folder) {
                    self.confirmed = true
                }
                self.selected = Some(map);
                self.update_selected(now, true, false, current);
                if self.confirmed {
                    self.close(now);
                    return sounds;
                }
            }
        }
        // the search box keeps the focus; a change re-lists 300 ms later (at once when it was emptied from one character)
        let before = self.search.clone();
        sounds.extend(self.edit.apply(&mut self.search, i.edits, false, 20));
        if self.search != before {
            if !self.search.is_empty() {
                self.relist_at = Some(now + 300.0)
            } else if before.chars().count() == 1 {
                self.relist_at = Some(now)
            }
        }
        if self.relist_at.is_some_and(|t| t < now) {
            self.relist_at = None;
            self.layout(now, current)
        }
        if i.down {
            self.step(now, true, current)
        }
        if i.up {
            self.step(now, false, current)
        }
        if i.enter || i.escape {
            self.close(now)
        }
        sounds
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        if !self.open {
            return;
        }
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let vw = w / r;
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        let a = prog(now, self.at, 300.0) * self.closed.map_or(1.0, |t| 1.0 - prog(now, t, 120.0));
        cv.rect(0.0, 0.0, w, h, [0.0; 3], 240.0 / 255.0 * a, false);
        if let Some(t) = self
            .texts
            .img(&self.l("JumpToDialog_Title"), 24.0, 0, true, h)
        {
            put(cv, &t, (2.0, 2.0), (0.0, 0.0), [255; 3], a)
        }
        // search box (right-aligned): the text 30 from the right edge, its icon 10 from it
        if self.closed.is_none() {
            crate::text_edit::text_box([vw / 2.0, 45.0, vw - 5.0, 78.0], r, &self.search, false)
        }
        let (q, placeholder) = if self.search.is_empty() {
            (self.l("SongSelection_TypeToBegin"), true)
        } else {
            (self.search.clone(), false)
        };
        if let Some(t) = self.texts.img(&q, 20.0, 0, false, h) {
            put(
                cv,
                &t,
                (vw - 30.0, 50.0),
                (1.0, 0.0),
                [255; 3],
                a * if placeholder { 0.6 } else { 1.0 },
            )
        }
        if let Some(t) = self.texts.img("\u{f002}", 22.0, 2, false, h) {
            put(cv, &t, (vw - 10.0, 52.0), (1.0, 0.0), [255; 3], a)
        }
        for y in [79.0, 440.0] {
            cv.rect(
                10.0 * r,
                y * r,
                (crate::width_scaled(vw) - 10.0) * r,
                (y + 1.0) * r,
                [255.0; 3],
                a,
                false,
            )
        }
        let label = format!("{}:", self.l("SongSelection_Collections"));
        if let Some(t) = self.texts.img(&label, 20.0, 0, true, h) {
            put(cv, &t, (10.0, 30.0), (0.0, 0.0), [254, 220, 97], a)
        }
        if self.closed.is_none() {
            // the rows: the additive box under the text, clipped to the area
            let from = cv.cmds.len();
            let row_w = vw - 30.0;
            for k in 0..self.items.len() {
                let y = TOP + ROW * k as f32 - self.scroll.pos;
                if y + ROW < TOP || y > TOP + VIEW {
                    continue;
                }
                let it = &self.items[k];
                let c = it.colour.at(now);
                let x = 10.0;
                cv.cmds.push(Cmd::Tris {
                    pts: vec![
                        (x * r, y * r),
                        ((x + row_w) * r, y * r),
                        ((x + row_w) * r, (y + ROW) * r),
                        (x * r, y * r),
                        ((x + row_w) * r, (y + ROW) * r),
                        (x * r, (y + ROW) * r),
                    ],
                    rgb: c,
                    alpha: it.alpha.at(now),
                    additive: true,
                });
                let title = self.maps[it.map].title.clone();
                if let Some(t) = self.texts.img(&title, 20.0, 0, true, h) {
                    put(cv, &t, (x, y + 5.0), (0.0, 0.0), [255; 3], 1.0)
                }
            }
            crate::keybinds::clip_y(&mut cv.cmds[from..], TOP * r, (TOP + VIEW) * r);
            if let (Some((x, y, th)), ta) = (self.thumb_rect(), self.thumb_alpha(now)) {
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
            if let (true, Some(caps)) = (self.picker, self.caps.clone()) {
                draw_button_sized(
                    cv,
                    &caps,
                    RESET[0],
                    RESET[1],
                    RESET[2],
                    RESET[3],
                    button_tint(RESET_COLOUR, self.reset.0, self.reset.1, now),
                    a,
                    r,
                );
                let label = self.reset_label.clone();
                if let Some(t) = self.texts.img(&label, 14.0 * RESET[3] / 18.0, 3, true, h) {
                    put(
                        cv,
                        &t,
                        (RESET[0] + RESET[2] / 2.0, RESET[1] + RESET[3] / 2.0),
                        (0.5, 0.5),
                        [255; 3],
                        a,
                    )
                }
            }
            self.dd.draw(cv, now, &mut self.texts, 1.0);
        }
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(title: &str, folder: &str, file: &str, played: i64) -> Map {
        Map {
            sort_title: title.into(),
            title: title.into(),
            folder: folder.into(),
            file: file.into(),
            md5: format!("{folder}/{file}"),
            last_played: played,
        }
    }

    fn input(edits: &[Edit]) -> In<'_> {
        In {
            mouse: (-1e4, -1e4),
            buttons: 0,
            wheel: 0.0,
            edits,
            up: false,
            down: false,
            enter: false,
            escape: false,
        }
    }

    /// As a picker: the pick stays lit with the mouse away, and the row picked before loses its colour.
    #[test]
    fn picker_keeps_only_the_pick_coloured() {
        let maps = vec![
            map("A - One", "a", "a.osu", 3),
            map("B - Two", "b", "b.osu", 2),
            map("C - Three", "c", "c.osu", 1),
        ];
        let mut j = JumpTo::new(&[]);
        j.picker = true;
        j.show(0.0, maps, vec![], None, 640.0, &Default::default());
        // a 640 x 480 px window: virtual units are pixels
        let at = |row: usize, buttons: i32| In {
            mouse: (100.0, TOP + ROW * (row as f32 + 0.5)),
            buttons,
            ..input(&[])
        };
        let (mut t, mut cur) = (0.0, None);
        let mut click = |j: &mut JumpTo, row: usize| {
            for b in [0, 1, 0] {
                t += 16.0;
                j.update(t, &at(row, b), cur, (640, 480));
                for e in j.take_events() {
                    if let Event::Select { map, .. } = e {
                        cur = Some(map)
                    }
                }
            }
        };
        click(&mut j, 0);
        click(&mut j, 1);
        // (the mouse leaves the rows)
        j.update(100.0, &input(&[]), Some(1), (640, 480));
        assert_eq!(
            (j.items[0].colour.at(500.0), j.items[1].colour.at(500.0)),
            ([255.0; 3], CORNFLOWER)
        );
        assert!(j.items[0].alpha.at(500.0) < 0.01 && j.items[1].alpha.at(500.0) == 0.6);
    }

    #[test]
    fn rows_one_per_set_newest_first_and_search() {
        let maps = vec![
            map("A - One", "a", "A - One [Hard].osu", 5),
            map("A - One", "a", "A - One [Easy].osu", 9),
            map("B - Two", "b", "B - Two [x].osu", 7),
            map("C - Three", "c", "C - Three [x].osu", 0),
        ];
        let mut j = JumpTo::new(&[]);
        j.show(
            0.0,
            maps,
            vec![("fav".into(), vec!["b/B - Two [x].osu".into()])],
            Some(2),
            854.0,
            &Default::default(),
        );
        // set a: its first file by name ([Easy]) stands for it; newest played first
        assert_eq!(j.items.iter().map(|i| i.map).collect::<Vec<_>>(), [1, 2, 3]);
        // the current map's row is highlighted
        assert_eq!(j.items[1].alpha.to, 0.6);
        assert_eq!(
            (j.items[0].alpha.at(0.0), j.items[1].colour.at(200.0)),
            (0.01, CORNFLOWER)
        );
        // a search re-lists 300 ms after the change
        j.update(16.0, &input(&[Edit::typed("t")]), Some(2), (1366, 768));
        assert_eq!(j.items.len(), 3);
        j.update(330.0, &input(&[]), Some(2), (1366, 768));
        assert_eq!(j.items.iter().map(|i| i.map).collect::<Vec<_>>(), [2, 3]);
        // the collection filter
        j.dd.select(1);
        j.layout(400.0, Some(2));
        assert_eq!(j.items.iter().map(|i| i.map).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn down_plays_the_next_row_and_enter_closes() {
        let maps = vec![
            map("A", "a", "a.osu", 3),
            map("B", "b", "b.osu", 2),
            map("C", "c", "c.osu", 1),
        ];
        let mut j = JumpTo::new(&[]);
        j.show(0.0, maps, vec![], Some(0), 854.0, &Default::default());
        j.update(
            16.0,
            &In {
                down: true,
                ..input(&[])
            },
            Some(0),
            (1366, 768),
        );
        assert_eq!(j.take_events(), [Event::Select { map: 1, play: true }]);
        assert_eq!(j.pool(), [0, 1, 2]);
        j.update(
            32.0,
            &In {
                enter: true,
                ..input(&[])
            },
            Some(1),
            (1366, 768),
        );
        assert_eq!(j.take_events(), [Event::Closed { selected: true }]);
        assert!(j.pool().is_empty());
    }

    #[test]
    fn a_clicked_row_lights_until_the_mouse_leaves() {
        let mut j = JumpTo::new(&[]);
        j.show(
            0.0,
            vec![
                map("A", "a", "x.osu", 0),
                map("B", "b", "x.osu", 0),
                map("C", "c", "x.osu", 0),
            ],
            vec![],
            Some(0),
            854.0,
            &Default::default(),
        );
        let i = |mouse, buttons| In {
            mouse,
            buttons,
            ..input(&[])
        };
        let (on, off) = ((160.0, 200.0), (-1e4, -1e4));
        let mut cur = Some(0);
        for (t, mouse, b) in [
            (16.0, on, 0),
            (32.0, on, 1),
            (48.0, on, 0),
            (200.0, on, 0),
            (216.0, off, 0),
            (500.0, off, 0),
        ] {
            j.update(t, &i(mouse, b), cur, (1366, 768));
            for e in j.take_events() {
                if let Event::Select { map, .. } = e {
                    cur = Some(map)
                }
            }
            if t == 200.0 {
                assert_eq!(
                    (j.items[1].alpha.at(t), j.items[1].colour.at(t)),
                    (0.6, CORNFLOWER)
                )
            }
        }
        // stable's hover-lost fade applies to the current row too: it goes (nearly) invisible, still tinted blue
        assert!(j.items[1].alpha.at(500.0) <= 0.001 && j.items[0].alpha.at(500.0) <= 0.001);
    }
}
