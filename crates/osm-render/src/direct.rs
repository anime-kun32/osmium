//! The osu!direct screen (opened from the main menu's osu!direct tab or D). Virtual units, 480 high, x from the left
//! (widescreen-aware managers) unless noted:
//! - background: the menu background, darkened toward 60 % (the mode change's BackgroundAlpha 0.6, eased 0.04 per 60 fps frame),
//!   parallax (mouse − centre) / 180, scale 1.01. The music pauses while the screen is open.
//! - search box (pTextBox 18, (20, 20), 300 wide, always focused): bold white text on (50,50,50,200) with a 2 px white border, a 2×27
//!   cursor pulsing 1 → 0.4 per second; info line 11 bold YellowGreen at (20, 40) ("Type to begin" → "Searching...").
//! - pButtons 100×20 at (330 / 435 / 540, 20): New (Orange), Top Rated (OrangeRed), Most Played (SkyBlue).
//! - "Status:" 11 bold at (5, 55) + dropdown (50, 54) 118 wide; "Mode:" (180, 55) + dropdown (220, 54) 85 wide; checkbox 0.88
//!   "Show already downloaded maps" at (320, 54).
//! - `searching` centred at (320, 240) of the 4:3 field, FadeIn(200) when a search starts, FadeOut(200) when it ends; the back button.
//! Searches run like stable's (on load "Newest", typing waits 600 ms, Enter at once, the buttons / dropdowns / checkbox restart it).
//! shortcut: no login and no network, so every search fails at once like stable's on a failed request (the spinner fades back out,
//! the info line stays on "Searching...", no results); upgrade with the osu-search request + result rows once login exists.
use crate::back::BackButton;
use crate::dialog::{button_caps, button_tint, draw_button_sized, prog, shadowed};
use crate::draw::{Canvas, Cmd};
use crate::options::{drop_row_motion, rrect, rrect_line, RAD};
use crate::select::wrapped_text;
use crate::skinned::{ease_out, Sp, Sprites};
use osm_assets::{Image, Resources, SkinLookup};
use osm_beatmap::judge::Input;
use std::{collections::HashMap, sync::Arc};

const WHITE: [u8; 3] = [255, 255, 255];
const PINK: [u8; 3] = [236, 117, 140];
const DARK_PINK: [u8; 3] = [187, 17, 119];
/// (label key, x, colour, search)
const BUTTONS: [(&str, f32, [u8; 3], &str); 3] =
    [("OnlineSelection_New", 330.0, [255, 165, 0], "Newest"), ("OnlineSelection_TopRated", 435.0, [255, 69, 0], "Top Rated"), ("OnlineSelection_MostPlayed", 540.0, [135, 206, 235], "Most Played")];
/// ranked status filter: (label key, value); "All" is value 4
const STATUS: [(&str, i32); 7] = [("MapStatus_All", 4), ("MapStatus_Ranked", 0), ("MapStatus_RankedPlayed", 7), ("MapStatus_Loved", 8),
    ("MapStatus_Qualified", 3), ("MapStatus_Pending", 2), ("MapStatus_Graveyard", 5)];
const MODES: [&str; 5] = ["All", "osu!", "osu!taiko", "osu!catch", "osu!mania"];
/// dropdowns: (x, y, width)
const DROPS: [(f32, f32, f32); 2] = [(50.0, 54.0, 118.0), (220.0, 54.0, 85.0)];
const CHECK: (f32, f32, f32) = (320.0, 54.0, 0.88);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action { None, Back }

/// One frame's input: mouse in window px, held buttons, typed text, Backspace / Enter / Esc presses; `taken`: an overlay has the mouse.
pub struct In<'a> { pub mouse: (f32, f32), pub buttons: i32, pub typed: &'a str, pub backspace: usize, pub enter: bool, pub escape: bool, pub taken: bool }

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face { Regular, Bold, Awesome }

/// Linear alpha fade from the value at the change.
#[derive(Clone, Copy)]
struct Fade { from: f32, to: f32, t0: f64, dur: f64 }
impl Fade {
    fn at(&self, now: f64) -> f32 { self.from + (self.to - self.from) * prog(now, self.t0, self.dur.max(1e-9)) }
    fn go(&mut self, to: f32, dur: f64, now: f64) { *self = Fade { from: self.at(now), to, t0: now, dur } }
}

pub struct Direct {
    fonts: HashMap<Face, fontdue::Font>,
    text: HashMap<(String, u32, Face, bool), Arc<Image>>,
    l: HashMap<&'static str, String>,
    caps: Option<(Sp, Sp, Sp)>, full: Option<Sp>, empty: Option<Sp>, spinner: Option<Sp>,
    back: BackButton,
    bg: Option<Arc<Image>>, dark: f32,
    query: String, last_search: Option<String>, next_search: f64, searching: bool, failed: bool, info: &'static str, spinner_a: Fade,
    status: usize, mode: usize, show_dl: bool, check_at: f64,
    /// open list (dropdown, since), closing list (dropdown, since, age at close), hovered row, header hovers, pressed row
    drop: Option<(usize, f64)>, drop_close: Option<(usize, f64, f64)>, drop_hov: Option<usize>, head_hov: [(bool, f64); 2], drop_press: Option<(usize, (f32, f32))>,
    /// button hovers (on, since), white flashes, pressed control (index: 0..3 buttons, 3 checkbox) and where
    btn_hov: [(bool, f64); 3], flash: [f64; 3], press: Option<(usize, (f32, f32))>,
    since: f64, prev_t: f64, prev_buttons: i32, inputs: Vec<Input>,
}

impl Direct {
    /// `l`: the localised string for a key; `bg`: the menu background and its current darkness (eased from there).
    pub fn new(skin: &SkinLookup, res: &[&Resources], l: impl Fn(&str) -> String, bg: Option<(Arc<Image>, f32)>, now: f64) -> Self {
        let font = |n: &str| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let fonts = [(Face::Regular, "Aller"), (Face::Bold, "Aller_Bd"), (Face::Awesome, "FontAwesome")].into_iter().filter_map(|(f, n)| Some((f, font(n)?))).collect();
        let get = |n: &str| skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp { img: Arc::new(f.img), scale: f.scale });
        let keys = ["SongSelection_TypeToBegin", "General_Searching", "General_Loading", "OnlineSelection_Status", "OnlineSelection_Mode",
            "OnlineSelection_ShowAlreadyDownloadedMaps"].into_iter().chain(BUTTONS.iter().map(|b| b.0)).chain(STATUS.iter().map(|s| s.0));
        let l = keys.map(|k| (k, l(k))).collect();
        let (bg, dark) = bg.map_or((None, 0.4), |(b, d)| (Some(b), d));
        Self { fonts, text: HashMap::new(), l, caps: button_caps(skin), full: get("circle-full"), empty: get("circle-empty"), spinner: get("searching"),
            back: BackButton::new(skin, res, true), bg, dark,
            query: String::new(), last_search: None, next_search: -1.0, searching: false, failed: false, info: "SongSelection_TypeToBegin",
            spinner_a: Fade { from: 0.0, to: 0.0, t0: now, dur: 0.0 },
            // the status list starts on All, then the screen's start selects Ranked (searching)
            status: 1, mode: 0, show_dl: false, check_at: f64::MIN,
            drop: None, drop_close: None, drop_hov: None, head_hov: [(false, f64::MIN); 2], drop_press: None,
            btn_hov: [(false, f64::MIN); 3], flash: [f64::MIN; 3], press: None, since: now, prev_t: now, prev_buttons: 0, inputs: vec![] }
    }

    /// A search: "Searching..." (a new one: the spinner fades in); none while one runs.
    fn search(&mut self, now: f64, new: bool) {
        if self.searching { return }
        self.searching = true;
        self.info = if new { "General_Searching" } else { "General_Loading" };
        if new { self.spinner_a.go(1.0, 200.0, now) }
        // shortcut: the request is not sent; it fails at once (handled on the next update, like an async response)
        self.failed = true;
    }

    /// A New / Top Rated / Most Played button: that search, the box back to its default (empty), the status list to Ranked (searches).
    fn preset(&mut self, now: f64, s: &str) {
        self.last_search = Some(s.into());
        self.query.clear();
        self.status = 1;
        self.search(now, true);
    }

    fn drop_rows(j: usize) -> usize { if j == 0 { STATUS.len() } else { MODES.len() } }

    fn drop_row(&self, j: usize, k: usize, now: f64) -> Option<(f32, f32)> {
        let n = Self::drop_rows(j);
        match (self.drop, self.drop_close) {
            (Some((o, t)), _) if o == j => drop_row_motion(k, n, now - t, None),
            (_, Some((o, t, age))) if o == j => drop_row_motion(k, n, age, Some(now - t)),
            _ => None,
        }
    }

    fn close_drop(&mut self, now: f64) {
        if let Some((j, t)) = self.drop.take() { self.drop_close = Some((j, now, now - t)) }
        self.drop_hov = None;
    }

    fn button_rect(i: usize) -> [f32; 4] { [BUTTONS[i].1, 20.0, BUTTONS[i].1 + 100.0, 40.0] }
    fn check_rect(&mut self, h: f32) -> [f32; 4] {
        let (x, y, s) = CHECK;
        let w = 20.0 * s + self.text_w(&self.l["OnlineSelection_ShowAlreadyDownloadedMaps"].clone(), 15.0 * s, Face::Regular, h);
        [x, y, x + w, y + 16.0 * s]
    }

    /// One frame; returns the sounds to play and the action.
    pub fn update(&mut self, now: f64, i: &In, (_, h): (usize, usize)) -> (Vec<&'static str>, Action) {
        let mut sounds = vec![];
        let r = h as f32 / 480.0;
        let dtf = ((now - self.prev_t).clamp(0.0, 100.0) / (1000.0 / 60.0)) as f32;
        self.prev_t = now;
        // toward BackgroundAlpha 0.6 (blackness 0.4)
        let d = 0.4 - self.dark;
        self.dark = if d.abs() > 0.001 { self.dark + d * dtf.min(1.0) * 0.04 } else { 0.4 };
        let buttons = if i.taken { 0 } else { i.buttons };
        let (pressed, released) = (buttons & !self.prev_buttons & 3, self.prev_buttons & !buttons & 3);
        self.prev_buttons = buttons;
        let m = if i.taken { (-1e4, -1e4) } else { (i.mouse.0 / r, i.mouse.1 / r) };
        let inside = |b: [f32; 4]| m.0 >= b[0] && m.0 < b[2] && m.1 >= b[1] && m.1 < b[3];
        let mut action = Action::None;
        // the failed request's response
        if std::mem::take(&mut self.failed) { self.spinner_a.go(0.0, 200.0, now); self.searching = false }
        // typing (the box keeps focus); a change searches 600 ms later, Enter at once
        let before = self.query.clone();
        for _ in 0..i.backspace { self.query.pop(); }
        self.query.extend(i.typed.chars().filter(|c| !c.is_control()));
        if self.query != before { self.next_search = now + 600.0 }
        if i.enter { self.next_search = now }
        if i.escape { sounds.push("menuback"); action = Action::Back }
        if self.last_search.is_none() {
            self.last_search = Some("Newest".into());
            self.search(now, true);
        } else if self.next_search >= 0.0 && self.next_search <= now {
            let changed = self.last_search.as_deref() != Some(self.query.as_str());
            if self.query.is_empty() {
                if changed && !matches!(self.last_search.as_deref(), Some("Newest" | "Top Rated" | "Most Played")) { self.last_search = Some("Newest".into()); self.search(now, true) }
            } else if !self.searching && changed {
                self.last_search = Some(self.query.clone());
                self.search(now, true);
                self.next_search = -1.0;
            }
        }
        // an open list is on top: its hovered row takes the highlight colour with a "click-short"
        let opt = self.drop.and_then(|(j, _)| {
            let (x, y, bw) = DROPS[j];
            (0..Self::drop_rows(j)).rev().find(|&k| m.0 >= x && m.0 <= x + bw + 2.0 && self.drop_row(j, k, now).is_some_and(|(oy, _)| m.1 >= y + oy && m.1 < y + oy + 17.0))
        });
        if self.drop.is_some() && opt != self.drop_hov { if opt.is_some() { sounds.push("click-short") } self.drop_hov = opt }
        for (j, &(x, y, bw)) in DROPS.iter().enumerate() {
            let on = opt.is_none() && self.drop.is_none_or(|d| d.0 == j) && inside([x, y, x + bw + 2.0, y + 15.0]);
            if on != self.head_hov[j].0 { self.head_hov[j] = (on, now); if on { sounds.push("click-short") } }
        }
        for b in 0..3 {
            let on = self.drop.is_none() && inside(Self::button_rect(b));
            if on != self.btn_hov[b].0 { self.btn_hov[b] = (on, now); if on { sounds.push("click-short") } }
        }
        let check = self.check_rect(h as f32);
        let (back_hov, back_click) = self.back.update(now, m, pressed != 0 && self.drop.is_none(), None, &mut sounds);
        if back_click { action = Action::Back }
        // presses: a list's row waits for its release within 10 units; anywhere else closes the list. A header opens its list;
        // buttons and the checkbox click on release over themselves (pSprite click confirmation)
        if pressed != 0 {
            if self.drop.is_some() {
                if let Some(k) = opt { self.drop_press = Some((k, m)) } else { self.close_drop(now) }
            } else if let Some(j) = (0..2).find(|&j| self.head_hov[j].0) {
                (self.drop, self.drop_close) = (Some((j, now)), None);
                sounds.push("select-expand");
            } else if let Some(b) = (0..3).find(|&b| self.btn_hov[b].0) { self.press = Some((b, m)) }
            else if inside(check) { self.press = Some((3, m)) }
        }
        if released != 0 {
            if let (Some((k, p)), Some((j, _))) = (self.drop_press.take(), self.drop) {
                if opt == Some(k) && (m.0 - p.0).hypot(m.1 - p.1) < 10.0 {
                    sounds.push("click-short-confirm");
                    self.close_drop(now);
                    if j == 0 { self.status = k } else { self.mode = k }
                    if self.last_search.as_deref().is_none_or(str::is_empty) { self.last_search = Some("Newest".into()) }
                    self.search(now, true);
                }
            }
            if let Some((c, _)) = self.press.take() {
                if c < 3 && inside(Self::button_rect(c)) {
                    sounds.push("click-short-confirm");
                    self.flash[c] = now;
                    self.preset(now, BUTTONS[c].3);
                } else if c == 3 && inside(check) {
                    self.show_dl = !self.show_dl;
                    self.check_at = now;
                    sounds.push(if self.show_dl { "check-on" } else { "check-off" });
                    self.search(now, true);
                }
            }
        }
        let _ = back_hov;
        self.inputs.push(Input { t: now as i32, x: i.mouse.0, y: i.mouse.1, keys: i.buttons });
        let cut = self.inputs.partition_point(|p| (p.t as f64) < now - 700.0);
        self.inputs.drain(..cut.saturating_sub(1));
        (sounds, action)
    }

    /// pSpriteText at stable `size`: pt = size·H/768, px = pt·4/3; shadowed unless `plain`.
    fn text_img(&mut self, s: &str, size: f32, face: Face, h: f32, plain: bool) -> Option<Arc<Image>> {
        let px = size * h / 768.0 * 4.0 / 3.0;
        let key = (s.to_string(), (px * 16.0) as u32, face, plain);
        if let Some(i) = self.text.get(&key) { return Some(i.clone()) }
        let img = wrapped_text(self.fonts.get(&face)?, s, px, None)?;
        let img = Arc::new(if plain { img } else { shadowed(&img) });
        self.text.insert(key, img.clone());
        Some(img)
    }

    fn text_w(&mut self, s: &str, size: f32, face: Face, h: f32) -> f32 { self.text_img(s, size, face, h, true).map_or(0.0, |i| i.w as f32 * 480.0 / h) }

    /// Text at virtual (x, y) with origin (ax, ay) of its box.
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, cv: &mut Canvas, s: &str, size: f32, face: Face, (x, y): (f32, f32), (ax, ay): (f32, f32), rgb: [u8; 3], alpha: f32, plain: bool) {
        if s.is_empty() || alpha <= 0.0 { return }
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let Some(img) = self.text_img(s, size, face, h, plain) else { return };
        let (iw, ih) = (img.w as f32, img.h as f32);
        cv.cmds.push(Cmd::Sprite { img, cx: (x * r - iw * ax).round() + iw / 2.0, cy: (y * r - ih * ay).round() + ih / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: rgb.map(|v| v as f32 / 255.0), alpha, additive: false });
    }

    fn sprite(cv: &mut Canvas, s: &Sp, (cx, cy): (f32, f32), scale: f32, rgb: [u8; 3], alpha: f32) {
        if alpha <= 0.0 { return }
        let k = 0.625 / s.scale as f32 * scale * cv.h as f32 / 480.0;
        cv.cmds.push(Cmd::Sprite { img: s.img.clone(), cx, cy, w: s.img.w as f32 * k, h: s.img.h as f32 * k, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: rgb.map(|v| v as f32 / 255.0), alpha, additive: false });
    }

    pub fn draw(&mut self, now: f64, (w, h): (usize, usize), sprites: &Sprites) -> Canvas {
        let mut cv = Canvas::new(w, h, 0);
        let (wf, hf, r) = (w as f32, h as f32, h as f32 / 480.0);
        let mouse = self.inputs.last().map_or((wf / 2.0, hf / 2.0), |p| (p.x, p.y));
        if let Some(bg) = &self.bg {
            let par = ((mouse.0 - wf / 2.0) / 180.0, (mouse.1 - hf / 2.0) / 180.0);
            let s = (wf / bg.w as f32).max(hf / bg.h as f32) * 1.01;
            cv.cmds.push(Cmd::Sprite { img: bg.clone(), cx: wf / 2.0 - par.0, cy: hf / 2.0 - par.1, w: bg.w as f32 * s, h: bg.h as f32 * s, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0 - self.dark; 3], alpha: 1.0, additive: false });
        }
        // spinner: GameBase's (4:3) manager, under this screen's
        if let Some(sp) = self.spinner.clone() { Self::sprite(&mut cv, &sp, (wf / 2.0, 240.0 * r), 1.0, WHITE, self.spinner_a.at(now)) }
        let labels = self.l.clone();
        let l = |k: &str| labels.get(k).cloned().unwrap_or_default();
        let (info, status_l, mode_l, check_l) = (l(self.info), l("OnlineSelection_Status"), l("OnlineSelection_Mode"), l("OnlineSelection_ShowAlreadyDownloadedMaps"));
        self.text(&mut cv, &info, 11.0, Face::Bold, (20.0, 40.0), (0.0, 0.0), [154, 205, 50], 1.0, false);
        // buttons
        if let Some(caps) = self.caps.clone() {
            for (b, &(key, x, col, _)) in BUTTONS.iter().enumerate() {
                draw_button_sized(&mut cv, &caps, x, 20.0, 100.0, 20.0, button_tint(col, self.btn_hov[b], self.flash[b], now), 1.0, r);
                self.text(&mut cv, &l(key), 14.0 * 20.0 / 18.0, Face::Regular, (x + 50.0, 30.0), (0.5, 0.5), WHITE, 1.0, false);
            }
        }
        self.text(&mut cv, &status_l, 11.0, Face::Bold, (5.0, 55.0), (0.0, 0.0), WHITE, 1.0, false);
        self.text(&mut cv, &mode_l, 11.0, Face::Bold, (180.0, 55.0), (0.0, 0.0), WHITE, 1.0, false);
        // checkbox: circle-full / -empty pink at (+8, +8), popping from ×1.2 (on) / ×0.8 (off) over 350 ms; label 15·size CentreLeft at (+20·size, +8)
        let (cx, cy, cs) = CHECK;
        let pop = if self.check_at == f64::MIN { 1.0 } else { let k = ease_out(prog(now, self.check_at, 350.0)); let s0 = if self.show_dl { 1.2 } else { 0.8 }; s0 + (1.0 - s0) * k };
        if let Some(b) = if self.show_dl { self.full.clone() } else { self.empty.clone() } { Self::sprite(&mut cv, &b, ((cx + 8.0) * r, (cy + 8.0) * r), cs * pop, PINK, 1.0) }
        self.text(&mut cv, &check_l, 15.0 * cs, Face::Regular, (cx + 20.0 * cs, cy + 8.0), (0.0, 0.5), WHITE, 1.0, false);
        // search box: the text box's background and border fill its 300-wide bounds, one line high
        let (bx, by) = (20.0, 20.0);
        let line = self.fonts.get(&Face::Bold).and_then(|f| f.horizontal_line_metrics(18.0 * hf / 768.0 * 4.0 / 3.0)).map_or(18.0, |m| m.new_line_size / r);
        rrect(&mut cv, bx, by, bx + 300.0, by + line, [0.0; 4], [50, 50, 50], 200.0 / 255.0, r);
        rrect_line(&mut cv, bx, by, bx + 300.0, by + line, [0.0; 4], 2.0, WHITE, 1.0, r);
        let q = self.query.clone();
        self.text(&mut cv, &q, 18.0, Face::Bold, (bx, by), (0.0, 0.0), WHITE, 1.0, true);
        // cursor: 2×27 white pixel (×0.625), fading 1 → 0.4 over each second (ease out)
        let cur_x = bx + (self.text_w(&q, 18.0, Face::Bold, hf) - 3.0).max(0.0);
        let blink = 1.0 - 0.6 * ease_out((((now - self.since) % 1000.0) / 1000.0) as f32);
        cv.rect(cur_x * r, (by + 2.0) * r, (cur_x + 1.25) * r, (by + 2.0 + 16.875) * r, [255.0; 3], blink, false);
        // dropdown headers: (0,0,0,128) box rounded 5, 13 pt text, chevron_down at (width − 8, 8); hovered: (187,17,119)
        let picks = [l(STATUS[self.status].0), MODES[self.mode].to_string()];
        for (j, &(x, y, bw)) in DROPS.iter().enumerate() {
            let (bg, a) = if self.head_hov[j].0 { (DARK_PINK, 1.0) } else { ([0; 3], 128.0 / 255.0) };
            rrect(&mut cv, x, y, x + bw + 2.0, y + 15.0, [RAD; 4], bg, a, r);
            self.text(&mut cv, &picks[j], 13.0, Face::Regular, (x + 2.0, y), (0.0, 0.0), WHITE, 1.0, false);
            self.text(&mut cv, "\u{f078}", 14.0, Face::Awesome, (x + bw - 8.0, y + 8.0), (0.5, 0.5), WHITE, 1.0, false);
        }
        // the open list: rows (width + 2) × 17, (0,0,0,240), hovered (187,17,119), 12 pt text padded (12, 3) × H/768 px, bold for the
        // current value, a black chevron_right 10 at (6, 9)
        if let Some(j) = self.drop.map(|d| d.0).or(self.drop_close.map(|c| c.0)) {
            let (x0, y0, bw) = DROPS[j];
            let n = Self::drop_rows(j);
            let hov = if self.drop.is_some() { self.drop_hov } else { None };
            for k in 0..n {
                let Some((oy, fa)) = self.drop_row(j, k, now) else { continue };
                let ry = y0 + oy;
                let (bg, ba) = if hov == Some(k) { (DARK_PINK, 1.0) } else { ([0; 3], 240.0 / 255.0) };
                let (top, bottom) = (if k == 0 { RAD } else { 0.0 }, if k + 1 == n { RAD } else { 0.0 });
                rrect(&mut cv, x0, ry, x0 + bw + 2.0, ry + 17.0, [top, top, bottom, bottom], bg, ba * fa, r);
                let (text, cur) = if j == 0 { (l(STATUS[k].0), k == self.status) } else { (MODES[k].to_string(), k == self.mode) };
                self.text(&mut cv, &text, 12.0, if cur { Face::Bold } else { Face::Regular }, (x0 + 12.0 * 480.0 / 768.0, ry + 3.0 * 480.0 / 768.0), (0.0, 0.0), WHITE, fa, false);
                self.text(&mut cv, "\u{f054}", 10.0, Face::Awesome, (x0 + 6.0, ry + 9.0), (0.5, 0.5), [0; 3], fa, false);
            }
        }
        self.back.draw(&mut cv, now, 1.0);
        crate::skinned::draw_cursor_inputs(&mut cv, sprites, &self.inputs, now as i32, r, |x, y| (x, y));
        cv
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct() -> Direct {
        let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &[], hires: true };
        Direct::new(&skin, &[], |k| k.to_string(), None, 0.0)
    }
    fn frame<'a>(typed: &'a str, enter: bool) -> In<'a> { In { mouse: (0.0, 0.0), buttons: 0, typed, backspace: 0, enter, escape: false, taken: false } }

    #[test]
    fn searches_on_load_then_after_typing() {
        let mut d = direct();
        d.update(0.0, &frame("", false), (640, 480));
        assert_eq!((d.last_search.as_deref(), d.info, d.searching), (Some("Newest"), "General_Searching", true));
        // the request fails on the next update: the spinner fades back out, the info line stays
        d.update(16.0, &frame("", false), (640, 480));
        assert!(!d.searching && d.spinner_a.to == 0.0 && d.info == "General_Searching");
        // typing waits 600 ms, then searches for the text
        d.update(32.0, &frame("abc", false), (640, 480));
        d.update(600.0, &frame("", false), (640, 480));
        assert_eq!(d.last_search.as_deref(), Some("Newest"));
        d.update(640.0, &frame("", false), (640, 480));
        assert_eq!((d.last_search.as_deref(), d.searching), (Some("abc"), true));
        // Esc leaves
        let mut esc = frame("", false);
        esc.escape = true;
        assert_eq!(d.update(700.0, &esc, (640, 480)).1, Action::Back);
    }

    #[test]
    fn header_click_opens_its_list_and_a_row_picks() {
        let mut d = direct();
        let at = |x: f32, y: f32, b: i32| In { mouse: (x, y), buttons: b, typed: "", backspace: 0, enter: false, escape: false, taken: false };
        d.update(0.0, &at(60.0, 60.0, 0), (640, 480));
        d.update(16.0, &at(60.0, 60.0, 1), (640, 480));
        assert_eq!(d.drop.map(|x| x.0), Some(0));
        // Graveyard (row 6) after the rows slid out: press + release on it
        let y = 54.0 + 16.5 * 7.0 + 5.0;
        d.update(500.0, &at(60.0, y, 0), (640, 480));
        d.update(516.0, &at(60.0, y, 1), (640, 480));
        d.update(532.0, &at(60.0, y, 0), (640, 480));
        assert_eq!((d.status, d.drop.is_none()), (6, true));
    }
}
