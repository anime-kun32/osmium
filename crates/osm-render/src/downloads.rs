//! The osu!direct downloads panel at the right edge (stable's OsuDirect component). Field 8 units: x counts from the right edge
//! (a TopLeft sprite at x has its left edge at W − x·ratio), y from the top.
//! - (0,0,0,180) background 120 × (list height + 20) at x 2 (2 units peek in), "osu!direct" 14 bold YellowGreen at (x, 50) and "panel"
//!   12 bold white at (x − 40, 58). Shown: everything moves +118 (400 ms out) so the panel's left edge is 120 in; hidden: back (400 ms
//!   out once anything was listed, else at once; never within 800 ms of the last show).
//! - It only exists while downloads are listed (or in osu!direct / with a beatmap dialog up): then shown while the mouse is over the
//!   background or past the window's right edge; a new download shows it for 2.8 s. Not drawn while playing.
//! - List (pScrollableArea at (panel left + 1, 70), 120 × 250; osu!direct: H − 70 high), rows 20 apart moving 500 ms (out):
//!   (40,40,40,150) 120 × 18 (hover (60,60,60,180) over 10 ms; click asks to cancel), progress (0,0,0,150) and (0,78,192) bars at (5, 10)
//!   110 × 5 (hover: alpha from the current to 0.7 over 600 ms, back to 0.4 on leave), "waiting..." / "initialising" / "45.3%" 9 at
//!   (5, 8) (with progress: at the bar's end, max 88, 2 up), the title 9 at (5, 0).
//! - A finished download fades out (300 ms) in place while the panel is open, else its row flies in from the right edge
//!   (every sprite at x 2 → 120 over 800 ms out, y + 70) fading out over 2500 ms.
use crate::dialog::{prog, shadowed};
use crate::draw::{Canvas, Cmd};
use crate::select::wrapped_text;
use crate::skinned::ease_out;
use osm_assets::{Image, Resources};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status { Waiting, Starting, Downloading, Done }

/// One listed download: `progress` once bytes arrive (0..1).
#[derive(Clone, Debug)]
pub struct Item { pub id: u64, pub title: String, pub status: Status, pub progress: Option<f64> }

/// One frame's input. `mouse` window px; `in_direct`: the osu!direct screen is up; `responding`: its beatmap dialog is up;
/// `playing`: stable's active play; `quiet`: playing with popups during gameplay off.
pub struct In<'a> { pub items: &'a [Item], pub mouse: (f32, f32), pub pressed: bool, pub wheel: f32, pub size: (usize, usize),
    pub in_direct: bool, pub responding: bool, pub playing: bool, pub quiet: bool }

/// A row: its item, slot y in the list (from, to, move start), hover (on, since, bg colour then, bar alpha then)
struct Row { item: Item, y: (f32, f32, f64), hov: (bool, f64, [f32; 4], f32) }

/// A finished row's last look: pane y (or screen y for a fly-out), start, fly-out (else fades in place)
struct Gone { item: Item, y: f32, t0: f64, fly: bool, bg: [f32; 4], bar_a: f32 }

const BG: [f32; 4] = [40.0, 40.0, 40.0, 150.0];
const BG_HOVER: [f32; 4] = [60.0, 60.0, 60.0, 180.0];

pub struct Panel {
    fonts: [Option<fontdue::Font>; 2],
    text: HashMap<(String, u32, bool), Arc<Image>>,
    /// panel x (field 8): from, to, start, duration (ease out)
    x: (f32, f32, f64, f64),
    visible: bool, last_show: f64, delay_close: bool, must_hide: bool, always: bool, list_h: f32,
    rows: Vec<Row>, gone: Vec<Gone>, scroll: f32,
}

impl Panel {
    pub fn new(res: &[&Resources]) -> Self {
        let font = |n: &str| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        Self { fonts: [font("Aller"), font("Aller_Bd")], text: HashMap::new(), x: (2.0, 2.0, 0.0, 0.0), visible: false, last_show: f64::MIN, delay_close: false,
            must_hide: true, always: false, list_h: 250.0, rows: vec![], gone: vec![], scroll: 0.0 }
    }

    fn x_at(&self, now: f64) -> f32 { let (a, b, t0, d) = self.x; a + (b - a) * ease_out(if d <= 0.0 { 1.0 } else { prog(now, t0, d) }) }

    /// The mouse (window px) is over the open panel: what is under it takes no input.
    pub fn over(&self, now: f64, mouse: (f32, f32), (w, h): (usize, usize)) -> bool {
        let r = h as f32 / 480.0;
        let b = self.bg_rect(now, w as f32 / r);
        !self.must_hide && mouse.0 / r >= b[0] && mouse.0 / r < b[2] && mouse.1 / r >= b[1] && mouse.1 / r < b[3]
    }

    fn show(&mut self, now: f64, extended: bool) {
        self.last_show = now + if extended { 2000.0 } else { 0.0 };
        if !self.visible { let x = self.x_at(now); self.x = (x, x + (120.0 - self.x.1), now, 400.0); self.visible = true }
    }

    fn hide(&mut self, now: f64) {
        if !self.visible || self.last_show + 800.0 > now { return }
        let x = self.x_at(now);
        self.x = (x, 2.0, now, if self.delay_close { 400.0 } else { 0.0 });
        self.visible = false;
        self.delay_close = true;
    }

    fn bg_rect(&self, now: f64, vw: f32) -> [f32; 4] { let x = vw - self.x_at(now); [x, 50.0, x + 120.0, 50.0 + self.list_h + 20.0] }

    /// One frame; returns a download to ask about cancelling (its row was clicked).
    pub fn update(&mut self, now: f64, i: &In) -> Option<u64> {
        let r = i.size.1 as f32 / 480.0;
        let vw = i.size.0 as f32 / r;
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        self.list_h = if i.in_direct { i.size.1 as f32 / r - 70.0 } else { 250.0 };
        if !i.items.is_empty() || i.responding { self.delay_close = true } else if i.in_direct { self.delay_close = false }
        self.always = i.in_direct || i.responding;
        self.must_hide = i.items.is_empty() && !self.always;
        let over = { let b = self.bg_rect(now, vw); m.0 >= b[0] && m.0 < b[2] && m.1 >= b[1] && m.1 < b[3] };
        if !self.must_hide && (self.always || (!i.playing && (over || m.0 > vw))) { self.show(now, false) } else { self.hide(now) }
        // rows: finished ones leave (fading in place while the panel is open, else flying in from the edge), the rest take their slots
        let open = self.visible;
        let mut n = 0;
        let mut rows = std::mem::take(&mut self.rows);
        rows.retain_mut(|row| {
            let Some(it) = i.items.iter().find(|it| it.id == row.item.id) else {
                let fly = !(open || i.quiet);
                let y = row.y.1 + if fly { 70.0 - self.scroll } else { 0.0 };
                self.gone.push(Gone { item: row.item.clone(), y, t0: now, fly, bg: row_bg(row, now), bar_a: bar_alpha(row, now) });
                return false
            };
            row.item = it.clone();
            true
        });
        for it in i.items {
            if !rows.iter().any(|r| r.item.id == it.id) {
                rows.push(Row { item: it.clone(), y: (f32::NAN, f32::NAN, now), hov: (false, f64::MIN, BG, 1.0) });
                self.show(now, true);
            }
        }
        rows.sort_by_key(|r| i.items.iter().position(|it| it.id == r.item.id));
        for row in &mut rows {
            let slot = n as f32 * 20.0;
            if row.y.1.is_nan() { row.y = (slot, slot, now) } else if row.y.1 != slot { row.y = (row_y(row, now), slot, now) }
            n += 1;
        }
        self.rows = rows;
        self.gone.retain(|g| now - g.t0 < if g.fly { 2500.0 } else { 300.0 });
        // the list scrolls when it is longer than its area
        let (px, top) = (vw - self.x_at(now) + 1.0, 70.0);
        let in_pane = self.visible && !i.responding && m.0 >= px && m.0 < px + 120.0 && m.1 >= top && m.1 < top + self.list_h;
        let max = (n as f32 * 20.0 + 40.0 - self.list_h).max(0.0);
        if in_pane { self.scroll = (self.scroll - i.wheel * 40.0).clamp(0.0, max) } else { self.scroll = self.scroll.min(max) }
        let mut abort = None;
        for row in &mut self.rows {
            let y = top + row_y(row, now) - self.scroll;
            let on = in_pane && m.0 < px + 120.0 && m.1 >= y && m.1 < y + 18.0;
            if on != row.hov.0 { row.hov = (on, now, row_bg(row, now), bar_alpha(row, now)) }
            if on && i.pressed { abort = Some(row.item.id) }
        }
        abort
    }

    fn text_img(&mut self, s: &str, size: f32, bold: bool, h: f32) -> Option<Arc<Image>> {
        let px = size * h / 768.0 * 4.0 / 3.0;
        let key = (s.to_string(), (px * 16.0) as u32, bold);
        if let Some(i) = self.text.get(&key) { return Some(i.clone()) }
        let img = Arc::new(shadowed(&wrapped_text(self.fonts[bold as usize].as_ref()?, s, px, None)?));
        self.text.insert(key, img.clone());
        Some(img)
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, cv: &mut Canvas, s: &str, size: f32, bold: bool, (x, y): (f32, f32), rgb: [u8; 3], alpha: f32) {
        if s.is_empty() || alpha <= 0.0 { return }
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let Some(img) = self.text_img(s, size, bold, h) else { return };
        let (iw, ih) = (img.w as f32, img.h as f32);
        cv.cmds.push(Cmd::Sprite { img, cx: (x * r).round() + iw / 2.0, cy: (y * r).round() + ih / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: rgb.map(|v| v as f32 / 255.0), alpha, additive: false });
    }

    /// One row's sprites at virtual (x, y) with the bars' alpha and an overall fade.
    #[allow(clippy::too_many_arguments)]
    fn draw_row(&mut self, cv: &mut Canvas, it: &Item, (x, y): (f32, f32), bg: [f32; 4], bar_a: f32, a: f32, flat: bool) {
        let r = cv.h as f32 / 480.0;
        let rect = |cv: &mut Canvas, x0: f32, y0: f32, w: f32, h: f32, c: [f32; 4], al: f32| if al > 0.0 && w > 0.0 { cv.rect(x0 * r, y0 * r, (x0 + w) * r, (y0 + h) * r, [c[0], c[1], c[2]], c[3] / 255.0 * al, false) };
        // (a fly-out puts every sprite at the same x)
        let dx = if flat { 0.0 } else { 5.0 };
        let p = it.progress.unwrap_or(0.0) as f32;
        rect(cv, x, y, 120.0, 18.0, bg, a);
        rect(cv, x + dx, y + 10.0, 110.0, 5.0, [0.0, 0.0, 0.0, 150.0], bar_a * a);
        rect(cv, x + dx, y + 10.0, p * 110.0, 5.0, [0.0, 78.0, 192.0, 255.0], bar_a * a);
        let (s, tx) = match (it.status, it.progress) {
            (Status::Waiting, _) => ("waiting...".to_string(), dx),
            (_, None) => ("initialising".to_string(), dx),
            (_, Some(p)) => (format!("{:.1}%", p * 100.0), dx + if flat { 0.0 } else { (p as f32 * 110.0).min(88.0) }),
        };
        self.text(cv, &s, 9.0, false, (x + tx, y + 8.0), [255; 3], a);
        self.text(cv, &it.title.clone(), 9.0, false, (x + dx, y), [255; 3], a);
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64, playing: bool, responding: bool) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let vw = w / r;
        // flown-out rows live in the overlay layer: drawn while playing too
        for g in std::mem::take(&mut self.gone) {
            let k = prog(now, g.t0, if g.fly { 2500.0 } else { 300.0 });
            if g.fly {
                let x = 2.0 + 118.0 * ease_out(prog(now, g.t0, 800.0));
                self.draw_row(cv, &g.item, (vw - x, g.y), g.bg, g.bar_a, 1.0 - k, true);
            } else if !playing {
                let y = 70.0 + g.y - self.scroll;
                self.draw_row(cv, &g.item, (vw - self.x_at(now) + 1.0, y), g.bg, g.bar_a, 1.0 - k, false);
            }
            self.gone.push(g);
        }
        let x = self.x_at(now);
        if playing || (self.must_hide && x == 2.0) { return }
        cv.rect((w - x * r).floor(), 50.0 * r, w - x * r + 120.0 * r, (50.0 + self.list_h + 20.0) * r, [0.0; 3], 180.0 / 255.0, false);
        self.text(cv, "osu!direct", 14.0, true, (vw - x, 50.0), [154, 205, 50], 1.0);
        self.text(cv, "panel", 12.0, true, (vw - (x - 40.0), 58.0), [255; 3], 1.0);
        if responding { return }
        let px = (vw - x + 1.0).ceil();
        cv.cmds.push(Cmd::Clip(Some([px * r, 70.0 * r, (px + 120.0) * r, (70.0 + self.list_h) * r])));
        let rows: Vec<_> = self.rows.iter().map(|row| (row.item.clone(), row_y(row, now), row_bg(row, now), bar_alpha(row, now))).collect();
        for (it, y, bg, ba) in rows { self.draw_row(cv, &it, (px, 70.0 + y - self.scroll), bg, ba, 1.0, false) }
        cv.cmds.push(Cmd::Clip(None));
    }
}

fn row_y(row: &Row, now: f64) -> f32 { let (a, b, t0) = row.y; a + (b - a) * ease_out(prog(now, t0, 500.0)) }

fn row_bg(row: &Row, now: f64) -> [f32; 4] {
    let (on, t, from, _) = row.hov;
    if t == f64::MIN { return BG }
    let to = if on { BG_HOVER } else { BG };
    let k = prog(now, t, 10.0);
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k)
}

fn bar_alpha(row: &Row, now: f64) -> f32 {
    let (on, t, _, from) = row.hov;
    if t == f64::MIN { return 1.0 }
    let to = if on { 0.7 } else { 0.4 };
    from + (to - from) * prog(now, t, 600.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(items: &[Item], mouse: (f32, f32)) -> In<'_> { In { items, mouse, pressed: false, wheel: 0.0, size: (640, 480), in_direct: false, responding: false, playing: false, quiet: false } }

    #[test]
    fn shows_for_new_downloads_then_hides_and_flies_finished_rows_out() {
        let mut p = Panel::new(&[]);
        assert!(p.update(0.0, &frame(&[], (0.0, 0.0))).is_none() && !p.visible);
        let it = Item { id: 1, title: "- new beginnings".into(), status: Status::Waiting, progress: None };
        p.update(100.0, &frame(std::slice::from_ref(&it), (0.0, 0.0)));
        assert!(p.visible && p.x.1 == 120.0);
        // held 2.8 s after the add, then slides back (400 ms)
        p.update(2800.0, &frame(std::slice::from_ref(&it), (0.0, 0.0)));
        assert!(p.visible);
        p.update(2950.0, &frame(std::slice::from_ref(&it), (0.0, 0.0)));
        assert!(!p.visible && p.x.1 == 2.0 && p.x.3 == 400.0);
        // finished while hidden: the row flies out
        p.update(4000.0, &frame(&[], (0.0, 0.0)));
        assert!(p.rows.is_empty() && p.gone.len() == 1 && p.gone[0].fly);
        // the mouse at the right edge shows it only while something is listed
        p.update(4100.0, &frame(&[], (639.5, 100.0)));
        assert!(!p.visible);
        p.update(4200.0, &frame(std::slice::from_ref(&it), (639.5, 100.0)));
        assert!(p.visible);
    }
}
