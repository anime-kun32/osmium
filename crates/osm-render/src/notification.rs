//! Bottom-right notifications (one box), see NOTES "Notifications".
//! A box is the `notification` texture in three slices (13 / stretched 13 / 30 texels high, field 8 = x from the right edge, TopRight at x 0)
//! tinted with the message colour, plus bold white text wrapped to 0.9 of the texture width. Boxes sit 28 units above the bottom; a new one
//! slides in from 100 units right (800 ms, OutElasticHalf) and pushes the others up by its height (800 ms, OutElasticQuarter). Fade in 200 ms,
//! out over the last 500 ms of 200 + duration (InQuad); hovering turns the box white (60 ms) and holds it, a click dismisses it (fade 100) and
//! runs its action. While popups are blocked (gameplay with `PopupDuringGameplay` off) new messages queue and come out one per 500 ms.
//! (Stable's top anchoring is never switched on; a hover colour fade starts from the colour shown, as its colour starts are.)
use crate::draw::{Canvas, Cmd};
use crate::select::wrapped_text;
use crate::skinned::Sp;
use osm_assets::{Image, Resources, SkinLookup};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU32, Ordering::Relaxed},
        Arc,
    },
};

static SOFT_ERRORS: AtomicU32 = AtomicU32::new(0);

/// An error stable catches and keeps running after (`GameBase.softHandle`), reported where the port reproduces it; shown by `SoftErrors`.
pub fn soft_error() {
    SOFT_ERRORS.fetch_add(1, Relaxed);
}

/// stable's soft-handled error count: each error counts for 1000 ms; the first one while none is counted shows the red
/// "An error occurred somewhere in osu! and has been reported. osu! will attempt to keep running." for 5000 ms.
/// shortcut: a third error while two are counted ends stable (the error is rethrown: its crash window); here it is only counted.
#[derive(Default)]
pub struct SoftErrors {
    until: Vec<f64>,
}

impl SoftErrors {
    pub const MESSAGE: &'static str = "An error occurred somewhere in osu! and has been reported. osu! will attempt to keep running.";
    /// Once per frame: whether to show the message now.
    pub fn poll(&mut self, now: f64) -> bool {
        self.until.retain(|&t| t > now);
        let mut show = false;
        for _ in 0..SOFT_ERRORS.swap(0, Relaxed) {
            show |= self.until.is_empty();
            self.until.push(now + 1000.0);
        }
        show
    }
}

/// XNA colours used by stable's callers
pub const RED: [u8; 3] = [255, 0, 0];
pub const DARK_RED: [u8; 3] = [139, 0, 0];
pub const BEIGE: [u8; 3] = [245, 245, 220];

struct Box_ {
    id: usize,
    text: String,
    img: Arc<Image>,
    /// stable's text size (fixed when shown) and the window height `img` was rendered at: re-rendered when it changes, as pText does
    size: f32,
    img_h: f32,
    colour: [u8; 3],
    dur: f64,
    action: Option<String>,
    /// virtual heights: whole box, stretched middle slice
    h: f32,
    mid: f32,
    start: f64,
    /// fade-out reference (creation, reset on hover changes)
    base: f64,
    hovered: bool,
    /// colour fade: (from, to, start)
    col: ([u8; 3], [u8; 3], f64),
    /// Movement (offset from the resting place, field-8 units): from, to, start, easing
    mv: ([f32; 2], [f32; 2], f64, u8),
    /// dismissed: (time, alpha then)
    gone: Option<(f64, f32)>,
}

type Msg = (String, [u8; 3], f64, Option<String>);

pub struct Notifications {
    font: Option<fontdue::Font>,
    tex: Option<Sp>,
    boxes: Vec<Box_>,
    next_id: usize,
    /// the last box shown, for the duplicate check
    last: Option<usize>,
    queue: VecDeque<Msg>,
    last_dequeue: f64,
    blocked: bool,
    prev_left: bool,
}

/// Easings 26 / 27: OutElastic with the phase scaled by `k` (0.5 / 0.25), period 0.3.
fn out_elastic_k(x: f64, k: f64) -> f64 {
    if x >= 1.0 {
        1.0
    } else {
        2f64.powf(-10.0 * x) * ((k * x - 0.075) * std::f64::consts::TAU / 0.3).sin() + 1.0
    }
}

impl Box_ {
    fn offset(&self, now: f64) -> [f32; 2] {
        let (a, b, t0, e) = self.mv;
        let x = ((now - t0) / 800.0).clamp(0.0, 1.0);
        let f = out_elastic_k(x, if e == 26 { 0.5 } else { 0.25 }) as f32;
        [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
    }
    fn alpha(&self, now: f64) -> f32 {
        if let Some((g, a)) = self.gone {
            return a * (1.0 - ((now - g) / 100.0).clamp(0.0, 1.0) as f32);
        }
        let fin = ((now - self.start) / 200.0).clamp(0.0, 1.0) as f32;
        let end = self.base + 200.0 + self.dur + if self.hovered { 60000.0 } else { 0.0 };
        let x = ((now - (end - 500.0)) / 500.0).clamp(0.0, 1.0) as f32;
        fin.min(1.0 - x * x)
    }
    fn colour(&self, now: f64) -> [f32; 3] {
        let (a, b, t) = self.col;
        let f = ((now - t) / 60.0).clamp(0.0, 1.0) as f32;
        std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * f) / 255.0)
    }
}

impl Notifications {
    /// The skin changed: its box texture, keeping the messages.
    pub fn reskin(&mut self, skin: &SkinLookup) {
        self.tex = skin.find("notification").map(|f| Sp {
            img: Arc::new(f.img),
            scale: f.scale,
        })
    }
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let font = res
            .iter()
            .find_map(|r| r.bytes("Aller_Bd"))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let tex = skin.find("notification").map(|f| Sp {
            img: Arc::new(f.img),
            scale: f.scale,
        });
        Self {
            font,
            tex,
            boxes: vec![],
            next_id: 0,
            last: None,
            queue: VecDeque::new(),
            last_dequeue: 0.0,
            blocked: false,
            prev_left: false,
        }
    }

    /// `ShowMessage(text)`: dark red, 100 ms per character.
    pub fn show_default(&mut self, text: &str, now: f64, h: f32) {
        self.show(
            text,
            DARK_RED,
            text.chars().count() as f64 * 100.0,
            None,
            now,
            h,
        )
    }

    /// `ShowMessage(text, colour, ms, action)`; `h` = window height in pixels. A click returns `action` from `update`.
    pub fn show(
        &mut self,
        text: &str,
        colour: [u8; 3],
        ms: f64,
        action: Option<String>,
        now: f64,
        h: f32,
    ) {
        if let Some(l) = self
            .last
            .and_then(|id| self.boxes.iter().find(|b| b.id == id))
        {
            if l.text == text && l.base + l.dur > now {
                return;
            }
        }
        if self.blocked {
            self.queue.push_back((text.into(), colour, ms, action));
            return;
        }
        let size = (9.0 - (h - 1024.0) / 256.0).max(7.0);
        let Some(img) = self.text(text, size, h) else {
            return;
        };
        let r = h / 480.0;
        let margin = self
            .tex
            .as_ref()
            .map_or(0.0, |t| t.img.w as f32 / t.scale as f32 * 0.625 * 0.05);
        // stable's measured height: the text bitmap's
        let th = img.h as f32 / r;
        let mid = (th - (26.875 - margin * 2.0)).max(0.0);
        let bh = 8.125 + mid + 18.75;
        // the others move up by the new box's height, from where their current movement ends
        for b in &mut self.boxes {
            let to = b.mv.1;
            b.mv = (to, [to[0], to[1] - bh], now, 27)
        }
        let id = self.next_id;
        self.next_id += 1;
        self.boxes.push(Box_ {
            id,
            text: text.into(),
            img: Arc::new(img),
            size,
            img_h: h,
            colour,
            dur: ms,
            action,
            h: bh,
            mid,
            start: now,
            base: now,
            hovered: false,
            col: (colour, colour, f64::MIN),
            mv: ([-100.0, 0.0], [0.0, 0.0], now, 26),
            gone: None,
        });
        self.last = Some(id);
    }

    /// The text bitmap at window height `h`: bold, white, wrapped to 0.9 of the texture width.
    fn text(&self, text: &str, size: f32, h: f32) -> Option<Image> {
        let (font, tex) = (self.font.as_ref()?, self.tex.as_ref()?);
        let inner = tex.img.w as f32 / tex.scale as f32 * 0.625 * 0.9;
        wrapped_text(
            font,
            text,
            size * h / 768.0 * 4.0 / 3.0,
            Some(inner * h / 480.0),
        )
    }

    /// Box rectangles in pixels: (x0, y0, x1, y1) of the background.
    fn rect(&self, b: &Box_, now: f64, (w, h): (f32, f32)) -> [f32; 4] {
        let (r, o) = (h / 480.0, b.offset(now));
        let tw = self
            .tex
            .as_ref()
            .map_or(152.5, |t| t.img.w as f32 / t.scale as f32 * 0.625);
        let right = w - o[0] * r;
        let top = (480.0 - b.h - 28.0 + o[1]) * r;
        [right - tw * r, top, right, top + b.h * r]
    }

    /// The box under `mouse` (window px); the newest is drawn on top, so it gets the mouse.
    fn box_at(&self, now: f64, mouse: (f32, f32), size: (f32, f32)) -> Option<usize> {
        (0..self.boxes.len()).rev().find(|&i| {
            let [x0, y0, x1, y1] = self.rect(&self.boxes[i], now, size);
            (x0..x1).contains(&mouse.0)
                && (y0..y1).contains(&mouse.1)
                && self.boxes[i].alpha(now) > 0.0
        })
    }
    /// A box is under `mouse`: it takes the mouse ahead of ordinary dialogs (stable's high-pass overlay layer).
    pub fn over(&self, now: f64, mouse: (f32, f32), size: (usize, usize)) -> bool {
        self.box_at(now, mouse, (size.0 as f32, size.1 as f32))
            .is_some()
    }

    /// Whether new messages queue (see `update`), set before anything this frame can show one.
    pub fn set_blocked(&mut self, blocked: bool) {
        self.blocked = blocked
    }

    /// Hover / click (left button) and the queue. `blocked`: new messages queue (stable's `!canDisplay`: in gameplay with popups
    /// off, or while input handling is off, e.g. the welcome sequence); `hide`: the shown ones fade out too (only the gameplay case);
    /// `playing`: clicks dismiss but run no action. Returns the clicked box's action and whether a click landed on a box.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        now: f64,
        mouse: (f32, f32),
        left: bool,
        size: (usize, usize),
        blocked: bool,
        hide: bool,
        playing: bool,
    ) -> (Option<String>, bool) {
        let (w, h) = (size.0 as f32, size.1 as f32);
        if hide && self.last_dequeue > 0.0 {
            self.last_dequeue = 0.0;
            for b in &mut self.boxes {
                let a = b.alpha(now);
                b.gone.get_or_insert((now, a));
            }
        }
        self.blocked = blocked;
        if !blocked && now > self.last_dequeue + 500.0 {
            if let Some((t, c, ms, a)) = self.queue.pop_front() {
                self.last_dequeue = now;
                self.show(&t, c, ms, a, now, h)
            }
        }
        self.boxes
            .retain(|b| b.alpha(now) > 0.0 || now < b.start + 200.0);
        let click = left && !self.prev_left;
        self.prev_left = left;
        let (mut action, mut took) = (None, false);
        let over = self.box_at(now, mouse, (w, h));
        for (i, b) in self.boxes.iter_mut().enumerate() {
            if b.gone.is_some() {
                continue;
            }
            let hov = over == Some(i);
            if hov != b.hovered {
                // hover: colour → white, fade-out pushed 60 s away; hover lost: back to the colour, fade-out restarts from now
                let cur = b.colour(now).map(|c| (c * 255.0).round() as u8);
                b.col = (cur, if hov { [255; 3] } else { b.colour }, now);
                b.hovered = hov;
                b.base = now;
            }
            if hov && click {
                b.gone = Some((now, b.alpha(now)));
                took = true;
                if !playing {
                    action = b.action.clone()
                }
            }
        }
        (action, took)
    }

    /// Under the cursor, like the other overlays.
    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        let Some(tex) = self.tex.clone() else { return };
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        for i in 0..self.boxes.len() {
            let b = &self.boxes[i];
            if b.img_h != h {
                if let Some(img) = self.text(&b.text, b.size, h) {
                    self.boxes[i].img = Arc::new(img)
                }
                self.boxes[i].img_h = h
            }
        }
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        let th = tex.img.h as f32 / tex.scale as f32;
        let tw = tex.img.w as f32 / tex.scale as f32 * 0.625;
        for b in &self.boxes {
            let a = b.alpha(now);
            if a <= 0.0 {
                continue;
            }
            let [x0, y0, x1, _] = self.rect(b, now, (w, h));
            let tint = b.colour(now);
            // slices: (texel rows, virtual height)
            let mut y = y0;
            for (t0, t1, vh) in [(0.0, 13.0, 8.125), (13.0, 26.0, b.mid), (26.0, 56.0, 18.75)] {
                if vh <= 0.0 {
                    continue;
                }
                cv.cmds.push(Cmd::Sprite {
                    img: tex.img.clone(),
                    cx: (x0 + x1) / 2.0,
                    cy: y + vh * r / 2.0,
                    w: x1 - x0,
                    h: vh * r,
                    ang: 0.0,
                    uv: [0.0, t0 / th, 1.0, t1 / th],
                    tint,
                    alpha: a,
                    additive: false,
                });
                y += vh * r;
            }
            // text TopLeft at 3 + margin + inner from the right edge, margin below the top
            let (iw, ih) = (b.img.w as f32, b.img.h as f32);
            let tx = (x1 - (3.0 + tw * 0.95) * r).round();
            cv.cmds.push(Cmd::Sprite {
                img: b.img.clone(),
                cx: tx + iw / 2.0,
                cy: (y0 + tw * 0.05 * r).round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: a,
                additive: false,
            });
        }
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(n: &mut Notifications, id: usize, h: f32, now: f64) {
        for b in &mut n.boxes {
            let to = b.mv.1;
            b.mv = (to, [to[0], to[1] - h], now, 27)
        }
        n.boxes.push(Box_ {
            id,
            text: format!("{id}"),
            img: Arc::new(Image {
                w: 1,
                h: 1,
                rgba: vec![0; 4],
            }),
            size: 9.0,
            img_h: 480.0,
            colour: RED,
            dur: 1000.0,
            action: Some("a".into()),
            h,
            mid: 0.0,
            start: now,
            base: now,
            hovered: false,
            col: (RED, RED, f64::MIN),
            mv: ([-100.0, 0.0], [0.0, 0.0], now, 26),
            gone: None,
        });
    }

    #[test]
    fn stacking_fade_hover() {
        let mut n = Notifications {
            font: None,
            tex: None,
            boxes: vec![],
            next_id: 0,
            last: None,
            queue: VecDeque::new(),
            last_dequeue: 0.0,
            blocked: false,
            prev_left: false,
        };
        boxed(&mut n, 0, 30.0, 0.0);
        boxed(&mut n, 1, 40.0, 100.0);
        assert_eq!(n.boxes[0].offset(900.0), [0.0, -40.0]);
        assert!(n.boxes[1].offset(50.0)[0] < 0.0);
        // fade: in over 200, out over [700, 1200]
        let b = &n.boxes[0];
        assert_eq!(b.alpha(100.0), 0.5);
        assert_eq!(b.alpha(500.0), 1.0);
        assert!((b.alpha(950.0) - 0.75).abs() < 1e-6);
        // hovering box 1 (resting at 480 − 40 − 28 = 412..452, right edge) holds it and a click returns its action
        let (w, h) = (640usize, 480usize);
        n.update(1000.0, (630.0, 430.0), false, (w, h), false, false, false);
        assert!(n.boxes[1].hovered && n.boxes[1].alpha(5000.0) == 1.0);
        let (a, took) = n.update(1010.0, (630.0, 430.0), true, (w, h), false, false, false);
        assert_eq!((a.as_deref(), took), (Some("a"), true));
        assert!(n.boxes[1].alpha(1200.0) == 0.0);
    }
}

#[cfg(test)]
mod play_warnings {
    #[test]
    fn two_warnings_stack_and_both_show() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut n = super::Notifications::new(&skin, &b);
        // the Player's order: the DisableMouseButtons reminder, then the volume warning
        n.show(
            "mouse buttons disabled",
            super::BEIGE,
            10000.0,
            None,
            0.0,
            1080.0,
        );
        n.show(
            "volume 0",
            super::RED,
            5000.0,
            Some("restore-volume".into()),
            0.0,
            1080.0,
        );
        n.update(1000.0, (0.0, 0.0), false, (1920, 1080), false, false, false);
        let r: Vec<_> = n
            .boxes
            .iter()
            .map(|b| (b.alpha(1000.0), n.rect(b, 1000.0, (1920.0, 1080.0))))
            .collect();
        assert!(r.len() == 2 && r.iter().all(|x| x.0 == 1.0));
        // the newer one at the bottom, the older right above it, not overlapping
        assert!(r[0].1[3] <= r[1].1[1] + 0.5, "{r:?}");
    }

    #[test]
    fn welcome_sequence_holds_messages_back() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut n = super::Notifications::new(&skin, &b);
        // input handling off (the intro): queued, nothing shown
        n.update(0.0, (0.0, 0.0), false, (1920, 1080), true, false, false);
        n.show(
            "Online: BanchoBot",
            super::BEIGE,
            8000.0,
            None,
            10.0,
            1080.0,
        );
        n.update(2000.0, (0.0, 0.0), false, (1920, 1080), true, false, false);
        assert!(n.boxes.is_empty());
        // input back on: it comes out
        n.update(3000.0, (0.0, 0.0), false, (1920, 1080), false, false, false);
        assert_eq!(n.boxes.len(), 1);
        // a message before the first update of the welcome sequence (a sign-in reply polled first that frame): held back too
        let mut n = super::Notifications::new(&skin, &b);
        n.set_blocked(true);
        n.show(
            "Welcome to Akatsuki!",
            super::BEIGE,
            8000.0,
            None,
            0.0,
            1080.0,
        );
        assert!(n.boxes.is_empty() && n.queue.len() == 1);
    }
}

#[cfg(test)]
mod long_words {
    #[test]
    fn a_word_wider_than_the_box_breaks_inside_it() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut n = super::Notifications::new(&skin, &b);
        n.show("Saved replay to /home/user/.local/share/osmium/Replays/someone_-_Some_Artist_-_Song_Title_Easy_2026-12-06_Osu.osr", super::RED, 5000.0, None, 0.0, 1080.0);
        let t = n.tex.as_ref().unwrap();
        let inner = t.img.w as f32 / t.scale as f32 * 0.625 * 0.9 * 1080.0 / 480.0;
        assert!(
            n.boxes[0].img.w as f32 <= inner + 1.0,
            "{} > {inner}",
            n.boxes[0].img.w
        );
    }

    #[test]
    fn resizing_the_window_re_renders_the_text() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = osm_assets::SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut n = super::Notifications::new(&skin, &b);
        n.show("Saved screenshot", super::RED, 5000.0, None, 0.0, 1080.0);
        let big = n.boxes[0].img.h;
        let mut cv = crate::draw::Canvas::new(960, 540, 0);
        n.draw(&mut cv, 100.0);
        let small = n.boxes[0].img.h;
        assert!(
            (small as f32 - big as f32 / 2.0).abs() <= 2.0,
            "{big} -> {small}"
        );
    }
}
