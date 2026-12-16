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
    pub name: String, pub score: i32, pub max_combo: i32,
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
pub struct Ranks { pub blank_low: bool, pub replay: bool, pub auto: bool }

/// A linear (`out`: quadratic ease-out) tween from `from` at `t0` to `to` over `ms`.
#[derive(Clone, Copy, Debug)]
struct Tween<T> { from: T, to: T, t0: f64, ms: f64, out: bool }

trait Lerp: Copy { fn lerp(self, b: Self, k: f32) -> Self; }
impl Lerp for f32 { fn lerp(self, b: f32, k: f32) -> f32 { self + (b - self) * k } }
impl Lerp for (f32, f32) { fn lerp(self, b: Self, k: f32) -> Self { (self.0.lerp(b.0, k), self.1.lerp(b.1, k)) } }
impl Lerp for [f32; 4] { fn lerp(self, b: Self, k: f32) -> Self { std::array::from_fn(|i| self[i].lerp(b[i], k)) } }

impl<T: Lerp> Tween<T> {
    fn fixed(v: T) -> Self { Self { from: v, to: v, t0: 0.0, ms: 0.0, out: false } }
    fn at(&self, now: f64) -> T {
        let k = if self.ms <= 0.0 { 1.0 } else { ((now - self.t0) / self.ms).clamp(0.0, 1.0) as f32 };
        self.from.lerp(self.to, if self.out { ease_out(k) } else { k })
    }
    /// A new tween from the current value.
    fn to(&mut self, v: T, now: f64, ms: f64, out: bool) { *self = Self { from: self.at(now), to: v, t0: now, ms, out } }
}

struct Entry {
    name: String, score: i32, combo: i32, rank: i32,
    /// the player's own row (its colour and the explosions when it moves up)
    tracking: bool, order: usize,
    /// keeps its rank text and alpha (the player's own online score); is the sent personal best
    fixed_rank: bool, personal_best: bool,
    /// background colour with its alpha byte (multiplies the sprite alpha when 1..254)
    colour: Tween<[f32; 4]>, pos: Tween<(f32, f32)>, alpha: Tween<f32>,
    /// shown (in one of the 6 slots); the alpha it fades to when shown (dimmer further down)
    visible: bool, target: f32,
    /// the name as drawn: cut to fit (once, the first time it shows)
    label: String, name_fixed: bool,
}

impl Entry {
    fn new(name: &str, score: i32, combo: i32, rank: i32, tracking: bool, order: usize) -> Self {
        let colour = if tracking { [250.0, 250.0, 250.0, 100.0] } else { [31.0, 115.0, 153.0, 150.0] };
        Self { name: name.to_string(), score, combo, rank, tracking, order, fixed_rank: false, personal_best: false, colour: Tween::fixed(colour), pos: Tween::fixed((0.0, 0.0)), alpha: Tween::fixed(0.0),
            visible: false, target: 1.0, label: name.to_string(), name_fixed: false }
    }
}

/// "#,#": digits grouped by commas, empty for 0.
fn grouped(v: i32) -> String {
    let s = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i).is_multiple_of(3) { out.push(',') } out.push(c) }
    if v == 0 { String::new() } else if v < 0 { format!("-{out}") } else { out }
}

pub struct Scoreboard {
    entries: Vec<Entry>, top_left: (f32, f32), pub always_visible: bool,
    /// the board's layer alpha and the 60 Hz tick it steps on
    alpha: f32, tick_acc: f64, last_now: f64,
    last_tracking_pos: usize, input_count: usize, ranks: Ranks,
    /// (start, position) of each "moved up" burst; the status line and when it was shown
    bursts: Vec<(f64, (f32, f32))>, status: Option<(String, f64)>,
    bg: Option<Sp>, explosion: [Option<Sp>; 2], fonts: [Option<fontdue::Font>; 3],
    text: RefCell<HashMap<(String, u32, bool), Option<Arc<Image>>>>,
    /// rows shown and the row's width (virtual units): stable's 6 and 90, or what a lazer skin layout's box holds (`fit_layout`)
    rows: usize, width: f32,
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
    pub fn new(skin: &SkinLookup, res: &[&Resources], player: &str, saved: Vec<Saved>, ranks: Ranks, top_left: (f32, f32), visible: bool, status: Option<String>, now: f64, h: f32) -> Option<Self> {
        if saved.is_empty() { return None }
        let font = |n: &str| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let builtin = |n: &str| skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp { img: Arc::new(f.img), scale: f.scale });
        let fonts = [font("Aller"), font("Aller_Lt"), font("Aller_Bd")];
        // non-Latin names need fallback fonts (fontconfig + font files, up to ~100 ms each): find them off the game thread now, not
        // when the row first shows mid-play
        let foreign: Vec<String> = saved.iter().map(|s| &s.name).chain([&player.to_string()]).filter(|n| !n.is_ascii()).cloned().collect();
        if let (Some(f), false) = (&fonts[0], foreign.is_empty()) { crate::select::warm_fallback_fonts(f.clone(), foreign); }
        let mut entries = vec![Entry::new(player, 0, 0, 0, true, 0)];
        // the listed scores (the personal best is added after them)
        let input_count = saved.iter().filter(|s| !s.personal_best).count();
        for (i, s) in saved.into_iter().enumerate() {
            let mut e = Entry::new(&s.name, s.score, s.max_combo, s.rank, false, i + 1);
            (e.fixed_rank, e.personal_best) = (s.fixed_rank, s.personal_best);
            if let Some(c) = s.colour { e.colour = Tween::fixed(c) }
            entries.push(e);
        }
        let mut b = Self { entries, top_left, always_visible: visible, alpha: 0.0, tick_acc: 0.0, last_now: now, last_tracking_pos: 0, input_count, ranks, bursts: vec![], status: None,
            bg: skin.find("menu-button-background").map(|f| Sp { img: Arc::new(f.img), scale: f.scale }),
            explosion: [builtin("scoreboard-explosion-1"), builtin("scoreboard-explosion-2")],
            fonts, text: Default::default(), rows: SHOWN, width: WIDTH };
        if let Some(s) = status { b.show_status(s, now) }
        b.reorder(now, h);
        Some(b)
    }

    /// A lazer skin layout's leaderboard box (its first one in `ruleset`'s section) sets the board's size: as many rows as fit its height
    /// at lazer's row pitch, each as wide as the box (less lazer's inset) unless the item collapses during gameplay (lazer then shows
    /// narrow rows while playing: stable's width stands for them). Without one: stable's 6 rows, 90 wide.
    pub fn fit_layout(&mut self, layout: Option<&crate::hud_layout::Layout>, ruleset: &str, now: f64, h: f32) {
        use crate::hud_layout::{self as hl, Kind, Place};
        let item = hl::places(layout, ruleset, Kind::Leaderboard).into_iter().find_map(|p| match p { Place::At(i) => Some(i), Place::Native => None });
        let (rows, width) = item.map_or((SHOWN, WIDTH), |i| {
            let (w, hh) = (i.size.0.unwrap_or(LAZER_BOX.0), i.size.1.unwrap_or(LAZER_BOX.1));
            let width = if i.collapse { WIDTH } else { ((w - LAZER_INSET) * SPACING / LAZER_ROW).max(WIDTH * 0.5) };
            (((hh + 2.5) / LAZER_ROW).floor().max(1.0) as usize, width)
        });
        if (rows, width) == (self.rows, self.width) { return }
        (self.rows, self.width) = (rows, width);
        // names are cut again for the new width
        for e in &mut self.entries { (e.label, e.name_fixed) = (e.name.clone(), false) }
        self.reposition(now, h);
    }

    /// `ShowStatus`: a bold 12 pt line above the board, fading out over 6 s.
    pub fn show_status(&mut self, s: String, now: f64) { self.status = Some((s, now)) }

    /// ToggleScoreboard: flips AlwaysVisible; in a break the new state is announced (`shown` / `hidden` texts).
    pub fn toggle(&mut self, in_break: bool, shown: String, hidden: String, now: f64) {
        self.always_visible = !self.always_visible;
        if in_break { self.show_status(if self.always_visible { shown } else { hidden }, now) }
    }

    /// One frame (`Player.UpdateScoreboard`): the layer fades ±0.08 per 60 Hz tick (out once the play is over, or outside breaks unless
    /// always visible); a changed score updates the live row and re-sorts. `h`: window height (for the name cut).
    pub fn update(&mut self, now: f64, score: i32, max_combo: i32, in_break: bool, over: bool, h: f32) {
        self.tick_acc += (now - self.last_now).max(0.0);
        self.last_now = now;
        let hide = over || (!in_break && !self.always_visible);
        while self.tick_acc >= 1000.0 / 60.0 {
            self.tick_acc -= 1000.0 / 60.0;
            self.alpha = if hide { (self.alpha - 0.08).max(0.0) } else { (self.alpha + 0.08).min(1.0) };
        }
        let me = self.entries.iter_mut().find(|e| e.tracking).unwrap();
        if me.score != score {
            (me.score, me.combo) = (score, max_combo);
            self.reorder(now, h);
        }
    }

    /// A multiplayer row's new score (stable's `HandleUpdate` from the player's score frame): re-sorted when it changed.
    pub fn set_row(&mut self, name: &str, score: i32, max_combo: i32, now: f64, h: f32) {
        let Some(e) = self.entries.iter_mut().find(|e| !e.tracking && e.name == name) else { return };
        if e.score == score { return }
        (e.score, e.combo) = (score, max_combo);
        self.reorder(now, h);
    }

    /// `Reorder`: sort (score down, then name, then creation), a burst + white flash when the player moved up, then `Reposition`.
    fn reorder(&mut self, now: f64, h: f32) {
        self.entries.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| crate::select::cmp_text(&a.name, &b.name)).then(a.order.cmp(&b.order)));
        let pos = self.entries.iter().position(|e| e.tracking).unwrap();
        if pos < self.last_tracking_pos {
            let me = &mut self.entries[pos];
            let c = me.colour.to;
            me.colour = Tween { from: [255.0; 4], to: c, t0: now, ms: 200.0, out: false };
            let p = me.pos.at(now);
            self.bursts.push((now, (p.0, p.1 + 15.0)));
        }
        self.last_tracking_pos = pos;
        self.reposition(now, h);
    }

    /// `Reposition`: the leader in the first slot, then the rows from 5 above the player (the top 6 when it is near the top), 36 apart
    /// from the board's corner; rows moving in or out fade over 600 ms, all slide over 600 ms (ease out); rank text = place (none past
    /// the known list in online rankings).
    fn reposition(&mut self, now: f64, h: f32) {
        let me = self.entries.iter().position(|e| e.tracking).unwrap();
        // the places that are known: the listed scores when watching a replay, else every row, less a trailing personal best
        let mut known = if self.ranks.replay && !self.ranks.auto { self.input_count as i32 - 1 } else { self.entries.len() as i32 - 1 };
        if !self.ranks.replay && self.entries.last().is_some_and(|e| e.personal_best) { known -= 1 }
        let mut first = me.saturating_sub(self.rows - 1);
        if first > 0 { first += 1 }
        let mut slot = 0;
        let n = self.input_count as f32;
        for i in 0..self.entries.len() {
            let shown = (i >= first && slot < self.rows) || i == 0;
            let e = &mut self.entries[i];
            if shown && !e.tracking && !e.fixed_rank { e.target = 0.8 - i as f32 / n * 0.3 }
            let place = i as i32 + 1;
            if !e.fixed_rank { e.rank = if self.ranks.blank_low && place > known { 0 } else { place } }
            let dest = (self.top_left.0, self.top_left.1 + SPACING * slot as f32);
            if e.visible != shown { e.alpha.to(if shown { e.target } else { 0.0 }, now, 600.0, false) }
            e.pos.to(dest, now, 600.0, true);
            if shown && !e.name_fixed {
                // cut to the row's width (stable: 90 units), with "..."
                let width = self.width;
                let fits = |s: &str| self.fonts[0].as_ref().and_then(|f| crate::select::text_image(f, s, 14.0 * h / 768.0 * 4.0 / 3.0)).is_none_or(|i| i.w as f32 / (h / 480.0) <= width);
                let mut cut = false;
                while !e.label.is_empty() && !fits(&e.label) { e.label.pop(); cut = true }
                if cut { e.label.push_str("...") }
                e.name_fixed = true;
            }
            e.visible = shown;
            if shown { slot += 1 }
        }
    }

    fn text_img(&self, s: &str, size: f32, bold: bool, h: f32) -> Option<Arc<Image>> {
        let px = size * h / 768.0 * 4.0 / 3.0;
        // Aller Light from 20 pt, bold for bold text
        let face = if bold { 2 } else if size * h / 768.0 >= 20.0 { 1 } else { 0 };
        self.text.borrow_mut().entry((s.to_string(), (px * 16.0) as u32, bold)).or_insert_with(|| {
            let f = self.fonts[face].as_ref().or(self.fonts[0].as_ref())?;
            Some(Arc::new(crate::dialog::shadowed(&crate::select::text_image(f, s, px)?, px * 0.75)))
        }).clone()
    }

    /// `draw` where a lazer skin layout puts the board (`DrawableGameplayLeaderboard` in `ruleset`'s section): each copy's box is the item's
    /// Width x Height with stable's board (its left edge at x 0, rows from `top` virtual) at the top-left. Lazer layouts put the board at a
    /// negative x to hide its rounded left edge; stable's text starts at that edge (the row backgrounds reach further left, off screen, like
    /// stable's), so a placed board keeps it on screen.
    pub fn draw_laid_out(&self, cv: &mut Canvas, sp: &Sprites, now: f64, ruleset: &str, top: f32) {
        use crate::hud_layout::{self as hl, Kind, Place};
        let mut layer = Canvas::new(cv.w, cv.h, 0);
        self.draw(&mut layer, sp, now);
        let r = cv.h as f32 / 480.0;
        // one stable row (SPACING virtual) as tall as one of lazer's (`DrawableGameplayLeaderboardScore.PANEL_HEIGHT` 38 + the flow's
        // 2.5 spacing), so the layout's scale gives lazer's size (stable's board is otherwise ~1.42x lazer's)
        let native = hl::Native { at: (0.0, top * r), k: SPACING * r / LAZER_ROW, rot: 0.0 };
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
                        Cmd::Tris { pts, .. } => for p in pts { p.0 -= left },
                        _ => {}
                    }
                }
            }
        }
    }

    /// The board's sprites (backgrounds, rank numbers, texts, bursts, the status line), at the layer alpha.
    pub fn draw(&self, cv: &mut Canvas, sp: &Sprites, now: f64) {
        if self.alpha <= 0.0 { return }
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let la = self.alpha;
        // a colour's alpha byte scales the sprite alpha when it is 1..254
        let byte = |a: f32| if a > 0.0 && a < 255.0 { a / 255.0 } else { 1.0 };
        // `scoreentry` text (fixed-width digits, 2.5 / 3 overlap) at `mult` from the left (`right`: the right edge) of `x`, top `y`
        let digits = |cv: &mut Canvas, s: &str, x: f32, y: f32, mult: f32, overlap: f32, right: bool, tint: (u8, u8, u8), a: f32| {
            let (glyphs, w) = text_layout(&sp.entry, s, true, overlap);
            let x0 = if right { x - w * 0.625 * mult } else { x };
            for (g, gx) in glyphs {
                let (gw, gh) = (g.img.w as f32 / g.scale as f32 * 0.625 * mult, g.img.h as f32 / g.scale as f32 * 0.625 * mult);
                sprite(cv, g, (x0 + gx * 0.625 * mult + gw / 2.0) * r, (y + gh / 2.0) * r, r, 0.625 * mult, 0.0, tint, a, false);
            }
        };
        // backgrounds (`menu-button-background`, origin (470, 20), scale 0.62), then the rank numbers, then the texts
        for e in &self.entries {
            let a = e.alpha.at(now) * la;
            let (Some(bg), true) = (&self.bg, a > 0.0) else { continue };
            let p = e.pos.at(now);
            let c = e.colour.at(now);
            let k = 0.62 * 0.625;
            let (bw, bh) = (bg.img.w as f32 / bg.scale as f32 * k, bg.img.h as f32 / bg.scale as f32 * k);
            let (x0, y0) = (p.0 - 470.0 * k, p.1 - 20.0 * k);
            let n = cv.cmds.len();
            sprite(cv, bg, (x0 + bw / 2.0) * r, (y0 + bh / 2.0) * r, r, k, 0.0, (c[0] as u8, c[1] as u8, c[2] as u8), a * byte(c[3]), false);
            // a wider row (lazer layout) stretches the background to its right by the extra width
            let extra = (self.width - WIDTH) * r;
            if let Some(Cmd::Sprite { cx, w, .. }) = cv.cmds.get_mut(n).filter(|_| extra != 0.0) { *w += extra; *cx += extra / 2.0 }
        }
        for e in &self.entries {
            let a = e.alpha.at(now) * la;
            if a <= 0.0 || e.rank <= 0 { continue }
            let p = e.pos.at(now);
            digits(cv, &e.rank.to_string(), p.0 + self.width - 8.0, p.1 - 2.0, 2.2, 3.0, true, (255, 255, 255), a * 80.0 / 255.0);
        }
        for e in &self.entries {
            let a = e.alpha.at(now) * la;
            if a <= 0.0 { continue }
            let p = e.pos.at(now);
            if let Some(img) = self.text_img(&e.label, 14.0, false, h) {
                let (iw, ih) = (img.w as f32, img.h as f32);
                cv.cmds.push(Cmd::Sprite { img, cx: (p.0 * r).round() + iw / 2.0, cy: ((p.1 - 2.0) * r).round() + ih / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: false });
            }
            let score = if e.score > 0 { grouped(e.score) } else { "-".into() };
            digits(cv, &score, p.0 + 2.0, p.1 + 18.0, 1.0, 2.5, false, (255, 255, 255), a);
            let combo = format!("{}{}", grouped(e.combo), if e.combo > 0 { "x" } else { "" });
            digits(cv, &combo, p.0 + self.width - 8.0, p.1 + 18.0, 1.0, 2.5, true, (153, 251, 255), a);
        }
        // moved up: `scoreboard-explosion-2` (CentreLeft, additive) stretching 1 → 6 wide and 1.2 high over 200 ms (ease out), fading over
        // 400; `-1` growing to 1.3 high over 700 ms, fading over 700
        for &(t0, (x, y)) in &self.bursts {
            let dt = (now - t0) as f32;
            for (i, (fade, grow, sx, sy)) in [(400.0, 200.0, 6.0, 1.2), (700.0, 700.0, 1.0, 1.3)].into_iter().enumerate().rev() {
                let Some(s) = &self.explosion[1 - i] else { continue };
                let a = (1.0 - dt / fade).max(0.0) * la;
                if a <= 0.0 { continue }
                let k = ease_out(dt / grow);
                let (vx, vy) = (1.0 + (sx - 1.0) * k, 1.0 + (sy - 1.0) * k);
                let (w, hh) = (s.img.w as f32 / s.scale as f32 * 0.625 * vx * r, s.img.h as f32 / s.scale as f32 * 0.625 * vy * r);
                cv.cmds.push(Cmd::Sprite { img: s.img.clone(), cx: x * r + w / 2.0, cy: y * r, w, h: hh, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: true });
            }
        }
        if let Some((s, t0)) = &self.status {
            let a = (1.0 - (now - t0) as f32 / 6000.0).max(0.0) * la;
            if let Some(img) = self.text_img(s, 12.0, true, h).filter(|_| a > 0.0) {
                let (iw, ih) = (img.w as f32, img.h as f32);
                let (x, y) = (self.top_left.0, self.top_left.1 - 5.0);
                cv.cmds.push(Cmd::Sprite { img, cx: (x * r).round() + iw / 2.0, cy: (y * r).round() - ih / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: false });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(scores: &[i32]) -> Scoreboard {
        let saved = scores.iter().enumerate().map(|(i, &s)| Saved { name: format!("p{i}"), score: s, max_combo: 10, rank: i as i32 + 1, ..Default::default() }).collect();
        Scoreboard::new(&SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &[], hires: false }, &[], "me", saved, Ranks::default(), (0.0, 205.0), true, None, 0.0, 480.0).unwrap()
    }

    /// Online (Top): the personal best keeps its own rank and full alpha; the player below the known list gets no number.
    #[test]
    fn online_ranks() {
        let mut saved: Vec<Saved> = [900, 800, 700].iter().enumerate().map(|(i, &s)| Saved { name: format!("p{i}"), score: s, rank: i as i32 + 1, ..Default::default() }).collect();
        saved.push(Saved { name: "me".into(), score: 100, rank: 4321, fixed_rank: true, personal_best: true, colour: Some([255.0, 69.0, 0.0, 150.0]), ..Default::default() });
        let ranks = Ranks { blank_low: true, ..Default::default() };
        let mut b = Scoreboard::new(&SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &[], hires: false }, &[], "me", saved, ranks, (0.0, 205.0), true, None, 0.0, 480.0).unwrap();
        let rank = |b: &Scoreboard, f: fn(&Entry) -> bool| b.entries.iter().find(|e| f(e)).unwrap().rank;
        // rows: p0 p1 p2 pb(100) me(0): known places = 5 − 1 − 1 (trailing personal best) = 3
        assert_eq!((rank(&b, |e| e.personal_best), rank(&b, |e| e.tracking), b.input_count), (4321, 0, 3));
        assert_eq!(b.entries.iter().find(|e| e.personal_best).unwrap().target, 1.0);
        // passing p2: 3rd, within the known places
        b.update(16.7, 750, 5, false, false, 480.0);
        assert_eq!(rank(&b, |e| e.tracking), 3);
        // with a local / friends ranking every place is numbered
        let mut l = board(&[900]);
        l.update(16.7, 1, 1, false, false, 480.0);
        assert_eq!(rank(&l, |e| e.tracking), 2);
    }

    #[test]
    fn grouping() { assert_eq!((grouped(0), grouped(999), grouped(1000), grouped(1234567)), (String::new(), "999".into(), "1,000".into(), "1,234,567".into())) }

    #[test]
    fn rows_follow_the_player_and_the_leader_stays() {
        let mut b = board(&[900, 800, 700, 600, 500, 400, 300, 200]);
        // at 0 the player is last (9th): the leader + rows 5..8 + the player
        let shown: Vec<_> = b.entries.iter().filter(|e| e.visible).map(|e| e.name.clone()).collect();
        assert_eq!(shown, ["p0", "p4", "p5", "p6", "p7", "me"]);
        b.update(16.7, 650, 5, false, false, 480.0);
        let me = b.entries.iter().position(|e| e.tracking).unwrap();
        assert_eq!((me, b.entries[me].rank), (3, 4));
        // moving up made a burst
        assert_eq!(b.bursts.len(), 1);
        let shown: Vec<_> = b.entries.iter().filter(|e| e.visible).map(|e| e.name.clone()).collect();
        assert_eq!(shown, ["p0", "p1", "p2", "me", "p3", "p4"]);
    }

    #[test]
    fn layer_fades_with_visibility_and_breaks() {
        let mut b = board(&[100]);
        b.always_visible = false;
        for k in 1..=30 { b.update(k as f64 * 1000.0 / 60.0, 0, 0, false, false, 480.0) }
        assert_eq!(b.alpha, 0.0);
        for k in 31..=60 { b.update(k as f64 * 1000.0 / 60.0, 0, 0, true, false, 480.0) }
        assert_eq!(b.alpha, 1.0);
    }
}
