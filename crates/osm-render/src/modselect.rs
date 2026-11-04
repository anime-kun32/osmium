//! Mod selection (a pDialog opened by song select's Mods button / F1 with flags 15), its per-slot
//! buttons and the mod rules of ModManager.
//! Look (640×480 virtual units, field 6): pDialog's (0,0,0,240) backdrop and title (`ModSelection_Title`, 24, shadowed, (2,2), wrapped)
//! fading in over 300 ms; top = title height + 52. "Score Multiplier: {0:0.00}x" (30, Centre at (vw/2, top − 20), colour to GreenYellow
//! above 1 / OrangeRed below / White over 400 ms); row 0 at y0 = top + 35 (the empty text measures 0). Section labels (24) at (20, y0 + 60·row
//! − 13): Difficulty Reduction (LimeGreen), Difficulty Increase (OrangeRed), Special (White). Slot icons `selection-mod-<mod>` Centre at
//! (240 + 66·col, y0 + 60·row), TransparentWhite: the slot's mod (or its first one when none) FadeIn 100, the others FadeOut 100; the
//! selected one ScaleTo 1.2 / RotateTo 0.1 over 400 ms OutElastic (back to 1 / 0 when not), each from its current value. `lighting` (SkyBlue,
//! additive) at the slot FadeTo 0.2 while a mod of it is on, 0 off, over 100 ms. Then the options "1. Reset All Mods" (OrangeRed, stays open)
//! and "2. Close" (Gray) at y0 + 180 / + 230, pDialog's buttons and entry animation.
//! Input (the dialog takes all of it): an icon click cycles its slot (right button: backwards), "check-on" / "check-off" when it changed,
//! hover "click-short" and the mod's `ModSelection_Mod_<Mod>` tooltip. Keys: the ModSelect bindings (Shift: Perfect, Nightcore, Cinema),
//! F1 / Enter / Esc close, 1 / 2 click the options.
//! shortcut: osmium! mode only (stable's taiko / catch / mania rows, key mods and their tooltips are not ported).
use crate::{back::out_elastic, bindings::{Bindings, LIST}, dialog::{button_caps, button_tint, draw_button, out_bounce, prog, shadowed},
    draw::{Canvas, Cmd}, select::wrapped_text, skinned::{ease_out, Sp}};
use osm_assets::{Image, Resources, SkinLookup};
use std::{collections::HashMap, sync::Arc};

pub const NF: i32 = 1; pub const EZ: i32 = 2; pub const HD: i32 = 8; pub const HR: i32 = 16; pub const SD: i32 = 32; pub const DT: i32 = 64;
pub const RX: i32 = 128; pub const HT: i32 = 256; pub const NC: i32 = 512; pub const FL: i32 = 1024; pub const AUTO: i32 = 2048;
pub const SO: i32 = 4096; pub const AP: i32 = 8192; pub const PF: i32 = 16384; pub const FI: i32 = 0x100000; pub const RANDOM: i32 = 0x200000;
pub const CINEMA: i32 = 0x400000; pub const TARGET: i32 = 0x800000; pub const KEY_MOD: i32 = 0x1F0F8000 | 0x2000000; pub const SCORE_V2: i32 = 0x20000000;
pub const MIRROR: i32 = 0x40000000;

/// in osmium! mode: drop the mania mods, then resolve the conflicts of `changed` (0: of every mod from NoFail to Mirror).
pub fn normalize(mut m: i32, changed: i32) -> i32 {
    m &= !(KEY_MOD | FI | RANDOM | MIRROR);
    let bits: Vec<i32> = if changed != 0 { vec![changed] } else { (0..31).map(|i| 1 << i).collect() };
    for b in bits {
        match m & b {
            CINEMA => m |= AUTO,
            NF => m &= !(SD | PF | AP | RX),
            EZ => m &= !HR,
            HR => m &= !EZ,
            SD => m &= !(NF | AP | RX),
            PF => m |= SD,
            DT => m &= !HT,
            NC => m |= DT,
            HT => m &= !(DT | NC),
            RX => m &= !(AP | NF | SD | PF),
            AP => m &= !(SO | RX | NF | SD | PF),
            SO => m &= !AP,
            _ => {}
        }
    }
    if m & AUTO != 0 { m &= !(SO | RX | AP | SD | PF) }
    m
}

/// in osmium! mode: the long names joined by ',' ("" for none); song select shows it.
pub fn mod_string(m: i32) -> String {
    let has = |b: i32| m & b != 0;
    let names = [(has(SCORE_V2), "ScoreV2"), (has(CINEMA), "Cinema"), (has(AUTO) && !has(CINEMA), "Auto"), (has(TARGET), "TargetPractice"),
        (has(SO), "SpunOut"), (has(EZ), "Easy"), (has(NF), "NoFail"), (has(HD), "Hidden"), (!has(HD) && has(FI), "FadeIn"), (has(NC), "Nightcore"),
        (has(DT) && !has(NC), "DoubleTime"), (has(HT), "HalfTime"), (has(HR), "HardRock"), (has(RX), "Relax"), (has(AP), "AutoPilot"), (has(PF), "Perfect"),
        (has(SD) && !has(PF), "SuddenDeath"), (has(FL), "Flashlight"), (has(4), "TouchDevice")];
    names.iter().filter(|n| n.0).map(|n| n.1).collect::<Vec<_>>().join(",")
}

/// (osmium! mode): the ModSelect binding of `key`, Shift picking the slot's second mod.
fn key_mod(binds: &Bindings, key: &str, shift: bool) -> i32 {
    let bound = |name: &str| LIST.iter().position(|l| l.0 == name).is_some_and(|i| binds.key(i) == key);
    let table = [("Easy", EZ, EZ), ("NoFail", NF, NF), ("HalfTime", HT, HT), ("HardRock", HR, HR), ("SuddenDeath", SD, PF), ("DoubleTime", DT, NC),
        ("Hidden", HD, HD), ("Flashlight", FL, FL), ("Relax", RX, RX), ("Autopilot", AP, AP), ("SpunOut", SO, SO), ("Auto", AUTO, CINEMA), ("ScoreV2", SCORE_V2, SCORE_V2)];
    table.iter().find(|t| bound(t.0)).map_or(0, |t| if shift { t.2 } else { t.1 })
}

/// Slots in osmium! mode: (row, col, mods cycled through).
const SLOTS: [(u8, u8, &[i32]); 13] = [(0, 0, &[EZ]), (0, 1, &[NF]), (0, 2, &[HT]), (1, 0, &[HR]), (1, 1, &[SD, PF]), (1, 2, &[DT, NC]), (1, 3, &[HD]),
    (1, 4, &[FL]), (2, 0, &[RX]), (2, 1, &[AP]), (2, 2, &[SO]), (2, 3, &[AUTO, CINEMA]), (2, 4, &[SCORE_V2])];

/// A transform from the value at its start (stable rebases them on the current value).
#[derive(Clone, Copy)]
struct Tw { from: f32, to: f32, t0: f64, ms: f64, elastic: bool }
impl Tw {
    fn at(v: f32) -> Self { Tw { from: v, to: v, t0: f64::MIN, ms: 0.0, elastic: false } }
    fn get(&self, now: f64) -> f32 {
        let p = if self.ms <= 0.0 { 1.0 } else { prog(now, self.t0, self.ms) };
        self.from + (self.to - self.from) * if self.elastic { out_elastic(p) } else { p }
    }
    fn go(&mut self, now: f64, to: f32, ms: f64, elastic: bool) { *self = Tw { from: self.get(now), to, t0: now, ms, elastic } }
}

struct Icon { m: i32, sp: Option<Sp>, alpha: Tw, scale: Tw, rot: Tw }
struct Slot { row: u8, col: u8, icons: Vec<Icon>, state: i32, light: Tw }

impl Slot {
    /// Show `m` (0 = none: the first icon at rest); true when the state changed.
    fn set(&mut self, now: f64, m: i32) -> bool {
        for i in &mut self.icons { i.alpha.go(now, 0.0, 100.0, false); i.scale.go(now, 1.0, 400.0, true); i.rot.go(now, 0.0, 400.0, true) }
        let old = self.state;
        let k = self.icons.iter().position(|i| i.m == m && m != 0);
        self.state = k.map_or(0, |k| self.icons[k].m);
        let i = &mut self.icons[k.unwrap_or(0)];
        i.alpha.go(now, 1.0, 100.0, false);
        if k.is_some() { i.scale.go(now, 1.2, 400.0, true); i.rot.go(now, 0.1, 400.0, true) }
        self.light.go(now, if self.state == 0 { 0.0 } else { 0.2 }, 100.0, false);
        old != self.state
    }
    /// The next mod of the slot (`back`: the previous one), none after the last.
    fn cycle(&mut self, now: f64, back: bool) -> bool {
        let ms: Vec<i32> = self.icons.iter().map(|i| i.m).collect();
        let (first, last) = if back { (ms[ms.len() - 1], ms[0]) } else { (ms[0], ms[ms.len() - 1]) };
        let to = if self.state == 0 { first } else if self.state == last { 0 }
            else { let k = ms.iter().position(|&m| m == self.state).unwrap() as isize + if back { -1 } else { 1 }; ms[k as usize] };
        self.set(now, to)
    }
    fn centre(&self, y0: f32) -> (f32, f32) { (240.0 + 66.0 * self.col as f32, y0 + 60.0 * self.row as f32) }
    /// the icon on show (the selected one, else the first)
    fn shown(&self) -> &Icon { self.icons.iter().find(|i| i.m == self.state).unwrap_or(&self.icons[0]) }
}

/// One frame of input: mouse in window px, buttons (1 left, 2 right), the first key pressed (XNA name), Shift held.
pub struct In { pub mouse: (f32, f32), pub buttons: i32, pub key: Option<&'static str>, pub shift: bool }

const OPTS: [(&str, [u8; 3]); 2] = [("ModSelection_Reset", [255, 69, 0]), ("General_Close", [128, 128, 128])];

pub struct ModSelect {
    /// opened at; closed at with the clicked option (fading out)
    open: Option<f64>, closed: Option<(f64, Option<usize>)>,
    slots: Vec<Slot>, lighting: Option<Sp>, caps: Option<(Sp, Sp, Sp)>,
    /// multiplier text colour (r, g, b)
    mult: [Tw; 3],
    /// per option: (hovered, since), flash start
    hover: [(bool, f64); 2], flash: [f64; 2],
    hover_slot: Option<usize>, prev_buttons: i32,
    /// option under a press waiting for its release, and the press point (virtual)
    pressed: Option<(usize, (f32, f32))>,
    regular: Option<fontdue::Font>, light: Option<fontdue::Font>,
    text: HashMap<(String, u32), Arc<Image>>,
    /// title text; (window size, its image) for the last size drawn
    title: String, title_img: Option<((usize, usize), Option<Arc<Image>>)>,
}

impl ModSelect {
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let get = |n: &str| skin.find(n).map(|f| Sp { img: Arc::new(f.img), scale: f.scale });
        let font = |n: &str| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let slots = SLOTS.iter().map(|&(row, col, ms)| Slot { row, col, state: 0, light: Tw::at(0.0), icons: ms.iter().map(|&m| Icon { m,
            sp: crate::ranking::MODS.iter().find(|x| x.0 == m).and_then(|x| get(&format!("selection-mod-{}", x.1))), alpha: Tw::at(0.0), scale: Tw::at(1.0), rot: Tw::at(0.0) }).collect() }).collect();
        Self { open: None, closed: None, slots, lighting: get("lighting"), caps: button_caps(skin), mult: [Tw::at(1.0); 3], hover: [(false, f64::MIN); 2], flash: [f64::MIN; 2],
            hover_slot: None, prev_buttons: 0, pressed: None, regular: font("Aller"), light: font("Aller_Lt"), text: HashMap::new(), title: String::new(), title_img: None }
    }

    /// Open (`ShowDialog`; then shows the current mods). `title`: `ModSelection_Title`; `buttons`: the mouse buttons held now.
    pub fn show(&mut self, now: f64, mods: &mut i32, buttons: i32, title: String) {
        if title != self.title { (self.title, self.title_img) = (title, None) }
        (self.open, self.closed, self.hover, self.flash, self.hover_slot, self.prev_buttons, self.pressed) = (Some(now), None, [(false, f64::MIN); 2], [f64::MIN; 2], None, buttons, None);
        for s in &mut self.slots { s.state = 0; s.light = Tw::at(0.0); for i in &mut s.icons { (i.alpha, i.scale, i.rot) = (Tw::at(0.0), Tw::at(1.0), Tw::at(0.0)) } }
        self.mult = [Tw::at(1.0); 3];
        self.refresh(now, mods);
    }
    pub fn active(&self) -> bool { self.open.is_some() && self.closed.is_none() }

    /// Normalise the mods and put every slot on them, then the multiplier text.
    fn refresh(&mut self, now: f64, mods: &mut i32) {
        *mods = normalize(*mods, 0);
        for b in (0..31).map(|i| 1i32 << i) {
            let Some(s) = self.slots.iter_mut().find(|s| s.icons.iter().any(|i| i.m == b)) else { continue };
            let on = *mods & b != 0;
            // a slot keeps the mod it shows while that one is still on
            if !on && s.state != 0 && *mods & s.state != 0 { continue }
            s.set(now, if on { b } else { 0 });
        }
        let k = Self::multiplier(*mods);
        let c = if k > 1.0 { [173.0, 255.0, 47.0] } else if k < 1.0 { [255.0, 69.0, 0.0] } else { [255.0; 3] };
        for (t, c) in self.mult.iter_mut().zip(c) { t.go(now, c / 255.0, 400.0, false) }
    }

    /// in osmium! mode (ScoreV2 uses its own table)
    pub fn multiplier(mods: i32) -> f64 { osm_beatmap::score::mod_multiplier(mods, mods & SCORE_V2 != 0) }

    /// Slot `k` changed, write it into the mods.
    fn changed(&mut self, now: f64, k: usize, mods: &mut i32) {
        let s = &self.slots[k];
        for i in &s.icons { *mods &= !i.m }
        *mods |= s.state;
        *mods = normalize(*mods, s.state);
        self.refresh(now, mods);
    }

    /// A mod key, the slot's state or first mod cycles, another of its mods is picked.
    fn toggle(&mut self, now: f64, m: i32, mods: &mut i32, sounds: &mut Vec<&'static str>) {
        let Some(k) = self.slots.iter().position(|s| s.icons.iter().any(|i| i.m == m)) else { return };
        let s = &mut self.slots[k];
        let changed = if s.state == m || s.icons[0].m == m { s.cycle(now, false) } else { s.set(now, m) };
        if changed { sounds.push(if s.state != 0 { "check-on" } else { "check-off" }) }
        self.changed(now, k, mods);
    }

    fn close(&mut self, now: f64, clicked: Option<usize>) { self.closed = Some((now, clicked)) }

    /// Layout: (top, first row's y) in virtual units.
    fn rows(&mut self, size: (usize, usize)) -> (f32, f32) {
        let title = self.title_image(size).map_or(0.0, |i| i.h as f32 / (size.1 as f32 / 480.0));
        let top = title + 2.0 + 50.0;
        (top, top + 35.0)
    }

    /// The slot under the mouse (virtual): its shown icon's box at its current scale.
    fn slot_at(&self, now: f64, m: (f32, f32), y0: f32) -> Option<usize> {
        self.slots.iter().position(|s| {
            let i = s.shown();
            let Some(sp) = &i.sp else { return false };
            let k = 0.625 * i.scale.get(now) / sp.scale as f32;
            let (c, hw, hh) = (s.centre(y0), sp.img.w as f32 * k / 2.0, sp.img.h as f32 * k / 2.0);
            (m.0 - c.0).abs() <= hw && (m.1 - c.1).abs() <= hh
        })
    }

    /// One frame; returns the sounds to play. `mods` is ModManager's current mods.
    pub fn update(&mut self, now: f64, i: &In, (w, h): (usize, usize), binds: &Bindings, mods: &mut i32) -> Vec<&'static str> {
        let mut sounds = vec![];
        if self.closed.is_some_and(|(t, _)| now - t >= 600.0) { self.open = None; self.closed = None }
        let (press, release) = (i.buttons & !self.prev_buttons, self.prev_buttons & !i.buttons);
        self.prev_buttons = i.buttons;
        if !self.active() { return sounds }
        let r = h as f32 / 480.0;
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        let (_, y0) = self.rows((w, h));
        let opt_y = y0 + 180.0;
        let at = self.open.unwrap();
        let vw = w as f32 / r;
        let mut hit = None;
        for k in 0..2 {
            let (x, y) = (vw / 2.0 - 230.0 + dx(k, at, now), opt_y + 50.0 * k as f32);
            let hov = m.0 >= x && m.0 < x + 460.0 && m.1 >= y && m.1 < y + 40.0;
            if hov != self.hover[k].0 { self.hover[k] = (hov, now); if hov { sounds.push("click-short") } }
            if hov { hit = Some(k) }
        }
        let slot = self.slot_at(now, m, y0);
        if slot != self.hover_slot { self.hover_slot = slot; if slot.is_some() { sounds.push("click-short") } }
        let digit = match i.key { Some("D1") => Some(0), Some("D2") => Some(1), _ => None };
        // the options are pDialog pButtons: click on release within 10 units of the press
        if press & 3 != 0 { self.pressed = hit.map(|k| (k, m)) }
        let released = if release & 3 != 0 { self.pressed.take().filter(|&(_, p)| (p.0 - m.0).hypot(p.1 - m.1) < 10.0).map(|(k, _)| k) } else { None };
        let pick = released.or(digit);
        if let Some(k) = pick {
            sounds.push("click-short-confirm");
            self.flash[k] = now;
            if k == 0 { *mods = 0; self.refresh(now, mods) } else { self.close(now, Some(k)) }
            return sounds;
        }
        if let (Some(k), true) = (slot, press & 3 != 0) {
            let s = &mut self.slots[k];
            // either button clicks (NOTES "Right mouse button clicks UI too"); backwards while the right one is held
            if s.cycle(now, i.buttons & 2 != 0) { sounds.push(if s.state != 0 { "check-on" } else { "check-off" }) }
            self.changed(now, k, mods);
        }
        match i.key {
            Some("F1" | "Enter" | "Escape") => self.close(now, None),
            Some(k) => { let mm = key_mod(binds, k, i.shift); if mm != 0 { self.toggle(now, mm, mods, &mut sounds) } }
            None => {}
        }
        sounds
    }

    /// The hovered icon's tooltip (`ModSelection_Mod_<Mod>`, `\n` as a line break); Cinema has none.
    pub fn tooltip(&self, loc: &HashMap<String, String>) -> Option<String> {
        if !self.active() { return None }
        let m = self.slots[self.hover_slot?].shown().m;
        let name = [(EZ, "Easy"), (NF, "NoFail"), (HT, "HalfTime"), (HR, "HardRock"), (SD, "SuddenDeath"), (PF, "Perfect"), (DT, "DoubleTime"), (NC, "Nightcore"),
            (HD, "Hidden"), (FL, "Flashlight"), (RX, "Relax"), (AP, "Relax2"), (SO, "SpunOut"), (AUTO, "Autoplay"), (SCORE_V2, "ScoreV2")].iter().find(|x| x.0 == m)?.1;
        loc.get(&format!("ModSelection_Mod_{name}")).map(|s| s.replace("\\n", "\n"))
    }

    /// Text at stable size `size` (pt = size·H/768, Aller Light from 20 pt), shadowed (effect 1), wrapped at `max` px; cached.
    fn img(&mut self, s: &str, size: f32, h: usize, max: Option<f32>) -> Option<Arc<Image>> {
        let pt = size * h as f32 / 768.0;
        let key = (s.to_string(), (pt * 16.0) as u32);
        if let Some(i) = self.text.get(&key) { return Some(i.clone()) }
        let f = if pt < 20.0 { &self.regular } else { &self.light };
        let i = Arc::new(shadowed(&wrapped_text(f.as_ref()?, s, pt * 4.0 / 3.0, max)?));
        self.text.insert(key, i.clone());
        Some(i)
    }

    /// pDialog's title: 24, wrapped to the width − 2 units
    fn title_image(&mut self, (w, h): (usize, usize)) -> Option<Arc<Image>> {
        if let Some((sz, i)) = &self.title_img { if *sz == (w, h) { return i.clone() } }
        let i = if self.title.is_empty() { None } else { self.img(&self.title.clone(), 24.0, h, Some(w as f32 - 4.0 * h as f32 / 480.0)) };
        self.title_img = Some(((w, h), i.clone()));
        i
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64, loc: &HashMap<String, String>, mods: i32) {
        let Some(at) = self.open else { return };
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let vw = w / r;
        let closed = self.closed;
        let close_k = |clicked: Option<usize>| match closed { None => 1.0, Some((t, c)) => 1.0 - prog(now, t, if clicked.is_some() && clicked == c { 600.0 } else { 120.0 }) };
        let base = prog(now, at, 300.0) * close_k(None);
        let l = |k: &str| loc.get(k).cloned().unwrap_or_else(|| k.to_string());
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        let quad = |cv: &mut Canvas, img: &Arc<Image>, x: f32, y: f32, tint: [f32; 3], alpha: f32| {
            if alpha > 0.0 { cv.cmds.push(Cmd::Sprite { img: img.clone(), cx: x.round() + img.w as f32 / 2.0, cy: y.round() + img.h as f32 / 2.0, w: img.w as f32, h: img.h as f32, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint, alpha, additive: false }) }
        };
        cv.rect(0.0, 0.0, w, h, [0.0; 3], 240.0 / 255.0 * base, false);
        if let Some(t) = self.title_image((cv.w, cv.h)) { quad(cv, &t, 2.0 * r, 2.0 * r, [1.0; 3], base) }
        let (top, y0) = self.rows((cv.w, cv.h));
        let mult = format!("Score Multiplier: {:.2}x", Self::multiplier(mods));
        if let Some(t) = self.img(&mult, 30.0, cv.h, None) {
            let c = self.mult.map(|t| t.get(now));
            quad(cv, &t, vw / 2.0 * r - t.w as f32 / 2.0, (top - 20.0) * r - t.h as f32 / 2.0, c, base);
        }
        for (row, (k, c)) in [("ModSelection_Reduction", [50.0, 205.0, 50.0]), ("ModSelection_Increase", [255.0, 69.0, 0.0]), ("ModSelection_Special", [255.0; 3])].into_iter().enumerate() {
            if let Some(t) = self.img(&l(k), 24.0, cv.h, None) { quad(cv, &t, 20.0 * r, (y0 + 60.0 * row as f32 - 13.0) * r, c.map(|v| v / 255.0), base) }
        }
        for (k, (key, colour)) in OPTS.iter().enumerate() {
            let a = ease_out(prog(now, at + 60.0 * k as f64, 800.0)) * close_k(Some(k));
            if a <= 0.0 { continue }
            let (x, y) = (vw / 2.0 - 230.0 + dx(k, at, now), y0 + 180.0 + 50.0 * k as f32);
            if let Some(caps) = &self.caps { draw_button(cv, caps, x, y, button_tint(*colour, self.hover[k], self.flash[k], now), a, r) }
            if let Some(t) = self.img(&format!("{}. {}", k + 1, l(key)), 14.0 * 40.0 / 18.0, cv.h, None) {
                quad(cv, &t, (x + 230.0) * r - t.w as f32 / 2.0, (y + 20.0) * r - t.h as f32 / 2.0, [1.0; 3], a);
            }
        }
        // icons (depth 0.94), then the lights over them (0.99, additive); the close fades them out from where they are
        let k = close_k(None);
        for light in [false, true] {
            for s in &self.slots {
                let (cx, cy) = s.centre(y0);
                let (sp, a, sc, rot, tint) = if light {
                    let Some(sp) = &self.lighting else { continue };
                    (sp, s.light.get(now), 1.0, 0.0, [135.0 / 255.0, 206.0 / 255.0, 235.0 / 255.0])
                } else {
                    let i = s.shown();
                    let Some(sp) = &i.sp else { continue };
                    // the icon fading out after a cycle is drawn under the shown one
                    for o in s.icons.iter().filter(|o| o.m != i.m) { if let Some(osp) = &o.sp { icon(cv, osp, cx, cy, o.scale.get(now), o.rot.get(now), o.alpha.get(now) * k, [1.0; 3], false, r) } }
                    (sp, i.alpha.get(now), i.scale.get(now), i.rot.get(now), [1.0; 3])
                };
                icon(cv, sp, cx, cy, sc, rot, a * k, tint, light, r);
            }
        }
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

/// pDialog's entry movement of option `k`: from x ± 40 (alternating, + first) over 800 ms OutBounce, 60·k ms late.
fn dx(k: usize, at: f64, now: f64) -> f32 { (if k % 2 == 0 { 40.0 } else { -40.0 }) * (1.0 - out_bounce(prog(now, at + 60.0 * k as f64, 800.0))) }

#[allow(clippy::too_many_arguments)]
fn icon(cv: &mut Canvas, sp: &Sp, x: f32, y: f32, scale: f32, ang: f32, alpha: f32, tint: [f32; 3], additive: bool, r: f32) {
    if alpha <= 0.0 { return }
    let k = 0.625 * scale / sp.scale as f32 * r;
    cv.cmds.push(Cmd::Sprite { img: sp.img.clone(), cx: x * r, cy: y * r, w: sp.img.w as f32 * k, h: sp.img.h as f32 * k, ang, uv: [0.0, 0.0, 1.0, 1.0], tint, alpha, additive });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare() -> ModSelect {
        let slots = SLOTS.iter().map(|&(row, col, ms)| Slot { row, col, state: 0, light: Tw::at(0.0),
            icons: ms.iter().map(|&m| Icon { m, sp: None, alpha: Tw::at(0.0), scale: Tw::at(1.0), rot: Tw::at(0.0) }).collect() }).collect();
        ModSelect { open: None, closed: None, slots, lighting: None, caps: None, mult: [Tw::at(1.0); 3], hover: [(false, f64::MIN); 2], flash: [f64::MIN; 2],
            hover_slot: None, prev_buttons: 0, pressed: None, regular: None, light: None, text: HashMap::new(), title: String::new(), title_img: None }
    }

    #[test]
    fn rules() {
        assert_eq!(normalize(HR | EZ, EZ), EZ);
        assert_eq!(normalize(HR | EZ, HR), HR);
        assert_eq!(normalize(DT | HT, HT), HT);
        assert_eq!(normalize(NC, 0), NC | DT);
        // only the changed mod's case runs: Perfect adds SD but keeps NoFail (SD itself would drop it)
        assert_eq!(normalize(PF | NF, PF), PF | SD | NF);
        assert_eq!(normalize(SD | NF, SD), SD);
        assert_eq!(normalize(AUTO | SD | HD, 0), AUTO | HD);
        assert_eq!(normalize(HD | FI | MIRROR, 0), HD);
        assert_eq!(mod_string(HD | HR | DT | NC), "Hidden,Nightcore,HardRock");
        assert_eq!(mod_string(0), "");
        assert!((ModSelect::multiplier(HD | HR) - 1.06 * 1.06).abs() < 1e-9);
        let b = Bindings::defaults();
        assert_eq!((key_mod(&b, "D", false), key_mod(&b, "D", true), key_mod(&b, "V", true), key_mod(&b, "P", false)), (DT, NC, CINEMA, 0));
    }

    #[test]
    fn slots_follow_keys_and_clicks() {
        let mut s = bare();
        let mut mods = HD | HR | NC;
        s.show(0.0, &mut mods, 0, String::new());
        assert_eq!(mods, HD | HR | NC | DT);
        let state = |s: &ModSelect, m: i32| s.slots.iter().find(|x| x.icons.iter().any(|i| i.m == m)).unwrap().state;
        assert_eq!((state(&s, HD), state(&s, DT), state(&s, EZ)), (HD, NC, 0));
        // D on NC: past the slot's last mod, off; again: DT
        let mut snd = vec![];
        s.toggle(10.0, DT, &mut mods, &mut snd);
        assert_eq!((mods, snd.as_slice()), (HD | HR, ["check-off"].as_slice()));
        s.toggle(20.0, DT, &mut mods, &mut snd);
        assert_eq!(mods, HD | HR | DT);
        // EZ turns HR off and its slot follows
        s.toggle(30.0, EZ, &mut mods, &mut snd);
        assert_eq!((mods, state(&s, HR)), (HD | DT | EZ, 0));
        // Shift+S picks Perfect directly (with SD); right-click cycles back to SD
        s.toggle(40.0, PF, &mut mods, &mut snd);
        assert_eq!(mods & (SD | PF), SD | PF);
        let k = s.slots.iter().position(|x| x.icons[0].m == SD).unwrap();
        s.slots[k].cycle(50.0, true);
        s.changed(50.0, k, &mut mods);
        assert_eq!(mods & (SD | PF), SD);
        // the shown icon grows to 1.2 with the selection
        assert!((s.slots[k].shown().scale.get(1000.0) - 1.2).abs() < 1e-3);
    }
}
