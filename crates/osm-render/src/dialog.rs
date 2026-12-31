//! Global dialogs (pDialog, buttons pButton), the one structure stable uses for
//! beatmap options, exit / delete confirmations, score / collection menus... `GameBase.ShowDialog`
//! queues; each update shows the first queued dialog when none is open and not in active gameplay; a closed dialog
//! leaves the queue and its sprites fade out on their own.
//! Look (all 640x480 virtual units, field 6 = top-left, width = window width / ratio): (0,0,0,240) full-screen quad, FadeIn 300; title pText
//! size 24 at (2,2), wrapped to the width − 2, white with shadow, FadeIn 300; option n is "n. text", a 460×40 button at (vw/2 − 230, y) with
//! y = title height + 52 + 50·i: `button-left` / `-right` caps scaled to 40 high, `button-middle` stretched between, tinted colour − 20
//! (hover: colour over 50 ms + "click-short"), text size 14·40/18 centred, white with shadow. Entry per option i: delay 60·i, Movement from
//! x ± 40 (alternating, + first) over 800 ms OutBounce (easing 33) and Fade 0→1 over 800 (ease out).
//! Click: "click-short-confirm", the button flashes white (back to its colour over 400 ms), the dialog closes: everything FadeOut 120, the
//! clicked button's sprites 600. Keys (InputTargetPriority.Dialog, the dialog eats all input while open): 1-9 click that option, Enter and
//! Esc close (Esc = the cancel path, no option picked).
use crate::draw::{Canvas, Cmd};
use crate::select::wrapped_text;
use crate::skinned::{ease_out, Sp};
use osm_assets::{Image, Resources, SkinLookup};
use std::{collections::VecDeque, sync::Arc};

/// One option: label, colour, and the id `Dialogs::update` reports when it is clicked (`None`: it only closes the dialog, like Cancel).
pub struct Opt {
    pub text: String,
    pub colour: [u8; 3],
    pub id: Option<&'static str>,
}

pub struct Dialog {
    pub title: String,
    pub opts: Vec<Opt>,
    /// a user whose panel shows at the top (a profile dialog), the buttons moved by (50, 60) (`ButtonOffset`) to make room
    pub panel: Option<i32>,
    /// a sprite (image, texture scale) Centre at 60 units above the screen centre, fading in and out with the title
    pub image: Option<(Arc<Image>, f32)>,
    /// the first button's y instead of under the title (`currentVerticalSpace` set by the caller)
    pub top: Option<f32>,
    /// stable's `HandleOverlayInput` (confirmations, profile menus, the editor's message boxes): it takes the mouse ahead of the
    /// notifications; ordinary dialogs sit under them, so a notification stays clickable over those
    pub overlay: bool,
}

impl Dialog {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            opts: vec![],
            panel: None,
            image: None,
            top: None,
            overlay: false,
        }
    }
    pub fn overlay(mut self) -> Self {
        self.overlay = true;
        self
    }
    pub fn with_panel(mut self, user: i32) -> Self {
        self.panel = Some(user);
        self
    }
    pub fn with_image(mut self, img: Arc<Image>, scale: f32) -> Self {
        self.image = Some((img, scale));
        self
    }
    pub fn buttons_at(mut self, y: f32) -> Self {
        self.top = Some(y);
        self
    }
    /// `AddOption`
    pub fn opt(
        mut self,
        text: impl Into<String>,
        colour: [u8; 3],
        id: Option<&'static str>,
    ) -> Self {
        self.opts.push(Opt {
            text: text.into(),
            colour,
            id,
        });
        self
    }
}

/// XNA colours stable's dialogs use
pub const YELLOW_GREEN: [u8; 3] = [154, 205, 50];
pub const ORANGE_RED: [u8; 3] = [255, 69, 0];
pub const GRAY: [u8; 3] = [128, 128, 128];
pub const RED: [u8; 3] = [255, 0, 0];

/// An open (or closing) dialog.
struct Shown {
    d: Dialog,
    at: f64,
    /// per option: (hovered, since), flash start
    hover: Vec<(bool, f64)>,
    flash: Vec<f64>,
    /// option under a press waiting for its release, and the press point (virtual)
    pressed: Option<(usize, (f32, f32))>,
    /// (time, clicked option)
    closed: Option<(f64, Option<usize>)>,
    /// text images for a window size: (size, title, labels)
    text: Option<((usize, usize), Option<Arc<Image>>, Vec<Option<Arc<Image>>>)>,
}

pub struct Dialogs {
    queue: VecDeque<Dialog>,
    cur: Option<Shown>,
    fading: Vec<Shown>,
    caps: Option<(Sp, Sp, Sp)>,
    light: Option<fontdue::Font>,
    regular: Option<fontdue::Font>,
}

/// Easing 33: OutBounce.
pub(crate) fn out_bounce(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x < 1.0 / 2.75 {
        7.5625 * x * x
    } else if x < 2.0 / 2.75 {
        let x = x - 1.5 / 2.75;
        7.5625 * x * x + 0.75
    } else if x < 2.5 / 2.75 {
        let x = x - 2.25 / 2.75;
        7.5625 * x * x + 0.9375
    } else {
        let x = x - 2.625 / 2.75;
        7.5625 * x * x + 0.984375
    }
}
pub(crate) fn prog(now: f64, t0: f64, ms: f64) -> f32 {
    ((now - t0) / ms).clamp(0.0, 1.0) as f32
}

/// Text effect 1: the string at (−d, +d) and (+d, +d) in (0,0,0,100), then the text; d = `shadow_offset(pt)`. Drawn into the text's own
/// bitmap as stable does (same size, the text at its origin, shadow pixels past the edges clipped).
pub(crate) fn shadowed(t: &Image, pt: f32) -> Image {
    let (w, h) = (t.w as usize, t.h as usize);
    let d = shadow_offset(pt);
    let cov: Vec<u8> = t.rgba.chunks(4).map(|p| p[3]).collect();
    let mut acc = vec![[0f32; 4]; w * h];
    let mut over = |i: usize, rgb: f32, a: f32| {
        let p = &mut acc[i];
        for c in 0..3 {
            p[c] = rgb * a + p[c] * (1.0 - a)
        }
        p[3] = a + p[3] * (1.0 - a)
    };
    for ox in [-d, d] {
        for y in 0..h {
            for x in 0..w {
                let v = shifted(&cov, w, h, x, y, ox, d);
                if v > 0.0 {
                    over(y * w + x, 0.0, v * 100.0 / 255.0)
                }
            }
        }
    }
    for (i, &c) in cov.iter().enumerate() {
        if c > 0 {
            over(i, 1.0, c as f32 / 255.0)
        }
    }
    let rgba = acc
        .iter()
        .flat_map(|p| {
            let a = p[3];
            let c = |v: f32| {
                if a > 0.0 {
                    (v / a * 255.0).round() as u8
                } else {
                    0
                }
            };
            [c(p[0]), c(p[1]), c(p[2]), (a * 255.0).round() as u8]
        })
        .collect();
    Image {
        w: w as u32,
        h: h as u32,
        rgba,
    }
}

/// The shadow copies' offset for text of `pt` points: clamp(pt / 14, 0.5, 1) px (stable's text renderer).
pub(crate) fn shadow_offset(pt: f32) -> f32 {
    (pt / 14.0).clamp(0.5, 1.0)
}

/// Coverage (0..1) at pixel (x, y) of `cov` (w × h, 0..255) drawn moved by (dx, dy) px: sampled bilinearly, as an antialiased draw at a
/// fractional position spreads it; nothing outside the image.
pub(crate) fn shifted(cov: &[u8], w: usize, h: usize, x: usize, y: usize, dx: f32, dy: f32) -> f32 {
    let (sx, sy) = (x as f32 - dx, y as f32 - dy);
    let (x0, y0) = (sx.floor(), sy.floor());
    let (fx, fy) = (sx - x0, sy - y0);
    let at = |xx: f32, yy: f32| {
        if xx < 0.0 || yy < 0.0 || xx as usize >= w || yy as usize >= h {
            0.0
        } else {
            cov[yy as usize * w + xx as usize] as f32 / 255.0
        }
    };
    (at(x0, y0) * (1.0 - fx) + at(x0 + 1.0, y0) * fx) * (1.0 - fy)
        + (at(x0, y0 + 1.0) * (1.0 - fx) + at(x0 + 1.0, y0 + 1.0) * fx) * fy
}

/// A button's tint: colour − 20, to the colour over 50 ms while hovered (`hover` = (on, since)), flashing white from `flash` over 400 ms.
pub(crate) fn button_tint(
    colour: [u8; 3],
    (hov, t): (bool, f64),
    flash: f64,
    now: f64,
) -> [f32; 3] {
    let c = colour.map(|v| v as f32 / 255.0);
    let dim = colour.map(|v| v.saturating_sub(20) as f32 / 255.0);
    let k = prog(now, t, 50.0);
    let k = if t == f64::MIN {
        0.0
    } else if hov {
        k
    } else {
        1.0 - k
    };
    let tint: [f32; 3] = std::array::from_fn(|j| dim[j] + (c[j] - dim[j]) * k);
    if flash != f64::MIN {
        let p = prog(now, flash, 400.0);
        tint.map(|v| 1.0 + (v - 1.0) * p)
    } else {
        tint
    }
}

/// The 460×40 pButton at virtual (x, y).
pub(crate) fn draw_button(
    cv: &mut Canvas,
    caps: &(Sp, Sp, Sp),
    x: f32,
    y: f32,
    tint: [f32; 3],
    a: f32,
    r: f32,
) {
    draw_button_sized(cv, caps, x, y, 460.0, 40.0, tint, a, r)
}

/// A `bw`×`bh` pButton at virtual (x, y): `caps` (left, middle, right) scaled to `bh` high (scale = size.Y / (h · 0.625)), the middle
/// stretched between them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_button_sized(
    cv: &mut Canvas,
    (left, mid, right): &(Sp, Sp, Sp),
    x: f32,
    y: f32,
    bw: f32,
    bh: f32,
    tint: [f32; 3],
    a: f32,
    r: f32,
) {
    let quad = |cv: &mut Canvas, img: &Arc<Image>, x: f32, y: f32, qw: f32, qh: f32| {
        if a > 0.0 {
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: x + qw / 2.0,
                cy: y + qh / 2.0,
                w: qw,
                h: qh,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint,
                alpha: a,
                additive: false,
            })
        }
    };
    let sc = |s: &Sp| bh / (s.img.h as f32 / s.scale as f32 * 0.625);
    let k = sc(left);
    let cw = left.img.w as f32 / left.scale as f32 * 0.625 * k;
    let mh = mid.img.h as f32 / mid.scale as f32 * 0.625 * sc(right);
    quad(cv, &left.img, x * r, y * r, cw * r, bh * r);
    quad(
        cv,
        &mid.img,
        (x + cw) * r,
        y * r,
        (bw - 2.0 * cw) * r,
        mh * r,
    );
    quad(
        cv,
        &right.img,
        (x + bw - cw) * r,
        y * r,
        cw * r,
        right.img.h as f32 / right.scale as f32 * 0.625 * sc(right) * r,
    );
}

/// `button-left` / `-middle` / `-right`
pub(crate) fn button_caps(skin: &SkinLookup) -> Option<(Sp, Sp, Sp)> {
    let get = |n: &str| {
        skin.find(n).map(|f| Sp {
            img: Arc::new(f.img),
            scale: f.scale,
        })
    };
    Some((
        get("button-left")?,
        get("button-middle")?,
        get("button-right")?,
    ))
}

impl Shown {
    /// Title height in virtual units (0 without a title).
    fn title_h(&self, r: f32) -> f32 {
        self.text
            .as_ref()
            .and_then(|t| t.1.as_ref())
            .map_or(0.0, |i| i.h as f32 / r)
    }
    /// First button's y (title bottom + 50; 0 without a title), plus the button offset.
    fn top(&self, r: f32) -> f32 {
        self.d.top.unwrap_or(if self.d.title.is_empty() {
            0.0
        } else {
            self.title_h(r) + 2.0 + 50.0
        }) + self.offset().1
    }
    fn offset(&self) -> (f32, f32) {
        if self.d.panel.is_some() {
            (50.0, 60.0)
        } else {
            (0.0, 0.0)
        }
    }
    /// x offset of option `i` (entry movement)
    fn dx(&self, i: usize, now: f64) -> f32 {
        let s = if i.is_multiple_of(2) { 40.0 } else { -40.0 };
        s * (1.0 - out_bounce(prog(now, self.at + 60.0 * i as f64, 800.0)))
    }
    fn entry_alpha(&self, i: usize, now: f64) -> f32 {
        ease_out(prog(now, self.at + 60.0 * i as f64, 800.0))
    }
    /// alpha factor of the close fade-out for option `i` (`None`: the backdrop / title)
    fn close_k(&self, i: Option<usize>, now: f64) -> f32 {
        let Some((t, clicked)) = self.closed else {
            return 1.0;
        };
        1.0 - prog(
            now,
            t,
            if i.is_some() && i == clicked {
                600.0
            } else {
                120.0
            },
        )
    }
    fn done(&self, now: f64) -> bool {
        self.closed.is_some_and(|(t, _)| now - t >= 600.0)
    }
}

impl Dialogs {
    /// The skin changed: its button sprites, keeping the dialogs.
    pub fn reskin(&mut self, skin: &SkinLookup) {
        self.caps = button_caps(skin)
    }
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        Self {
            queue: VecDeque::new(),
            cur: None,
            fading: vec![],
            caps: button_caps(skin),
            light: font("Aller_Lt"),
            regular: font("Aller"),
        }
    }

    /// `ShowDialog`: queued, shown once no other dialog is open.
    pub fn show(&mut self, d: Dialog) {
        self.queue.push_back(d)
    }
    /// A dialog is open or waiting.
    pub fn active(&self) -> bool {
        self.cur.is_some() || !self.queue.is_empty()
    }
    /// a dialog is on screen (GameBase)
    pub fn open(&self) -> bool {
        self.cur.is_some()
    }
    /// the dialog on screen takes overlay input (see `Dialog::overlay`)
    pub fn overlay_open(&self) -> bool {
        self.cur.as_ref().is_some_and(|s| s.d.overlay)
    }

    fn close(&mut self, now: f64, clicked: Option<usize>) {
        if let Some(mut s) = self.cur.take() {
            s.closed = Some((now, clicked));
            self.fading.push(s)
        }
    }

    /// One frame. `mouse` in window px, `(press, release)` = a left/right button went down / up this frame, `keys` = '1'..'9', '\n' (Enter), '\x1b' (Esc); `gameplay`: actually playing (not paused, not in a break) without the extended chat, where no
    /// dialog opens. Returns the sounds to play (the first through stable's UI-sound throttle, `click-short` hovers) and the picked option id.
    pub fn update(
        &mut self,
        now: f64,
        mouse: (f32, f32),
        (press, release): (bool, bool),
        keys: &[char],
        (w, h): (usize, usize),
        gameplay: bool,
    ) -> (Vec<&'static str>, Option<&'static str>) {
        let mut sounds = vec![];
        self.fading.retain(|s| !s.done(now));
        if self.cur.is_none() && !gameplay {
            if let Some(d) = self.queue.pop_front() {
                let n = d.opts.len();
                self.cur = Some(Shown {
                    d,
                    at: now,
                    hover: vec![(false, f64::MIN); n],
                    flash: vec![f64::MIN; n],
                    pressed: None,
                    closed: None,
                    text: None,
                });
            }
        }
        let r = h as f32 / 480.0;
        self.layout((w, h));
        let Some(s) = &mut self.cur else {
            return (sounds, None);
        };
        let (vw, m) = (w as f32 / r, (mouse.0 / r, mouse.1 / r));
        let top = s.top(r);
        let mut hit = None;
        for i in 0..s.d.opts.len() {
            let (x, y) = (
                crate::half_width_scaled(vw) - 230.0 + s.offset().0 + s.dx(i, now),
                top + 50.0 * i as f32,
            );
            let hov = m.0 >= x && m.0 < x + 460.0 && m.1 >= y && m.1 < y + 40.0;
            if hov != s.hover[i].0 {
                s.hover[i] = (hov, now);
                if hov {
                    sounds.push("click-short")
                }
            }
            if hov {
                hit = Some(i)
            }
        }
        // pButtons click on release: the option pressed, if the mouse moved < 10 units since
        if press {
            s.pressed = hit.map(|i| (i, m));
            if hit.is_some() {
                crate::click::landed()
            }
        }
        let released = if release {
            s.pressed
                .take()
                .filter(|&(_, p)| (p.0 - m.0).hypot(p.1 - m.1) < 10.0)
                .map(|(i, _)| i)
        } else {
            None
        };
        let pick = released.or_else(|| {
            keys.iter()
                .filter_map(|k| k.to_digit(10))
                .map(|d| d as usize)
                .find(|&d| d >= 1 && d <= s.d.opts.len())
                .map(|d| d - 1)
        });
        if let Some(i) = pick {
            sounds.push("!click-short-confirm");
            s.flash[i] = now;
            let id = s.d.opts[i].id;
            self.close(now, Some(i));
            return (sounds, id);
        }
        if keys.iter().any(|&k| k == '\n' || k == '\x1b') {
            self.close(now, None)
        }
        (sounds, None)
    }

    /// Text images for a window size (pSpriteText: pt = size·H/768, px = pt·4/3, Aller Light from 20 pt; the option buttons are pButtons, whose
    /// text is always Aller, face 1); the title wraps at the width − 2 units.
    fn layout(&mut self, (w, h): (usize, usize)) {
        let (light, regular) = (&self.light, &self.regular);
        let img = |s: &str, size: f32, max: Option<f32>, button: bool| {
            let pt = size * h as f32 / 768.0;
            let f = if pt < 20.0 || button { regular } else { light };
            f.as_ref()
                .and_then(|f| wrapped_text(f, s, pt * 4.0 / 3.0, max))
                .map(|i| Arc::new(shadowed(&i, pt)))
        };
        for s in self.cur.iter_mut().chain(self.fading.iter_mut()) {
            if s.text.as_ref().is_some_and(|t| t.0 == (w, h)) {
                continue;
            }
            let title = if s.d.title.is_empty() {
                None
            } else {
                img(
                    &s.d.title,
                    24.0,
                    Some(w as f32 - 4.0 * h as f32 / 480.0),
                    false,
                )
            };
            let labels =
                s.d.opts
                    .iter()
                    .enumerate()
                    .map(|(i, o)| {
                        let t = format!("{}. {}", i + 1, o.text);
                        let size = 14.0 * 40.0
                            / 18.0
                            / if t.find('\n').is_some_and(|p| p > 0) {
                                2.0
                            } else {
                                1.0
                            };
                        img(&t, size, None, true)
                    })
                    .collect();
            s.text = Some(((w, h), title, labels));
        }
    }

    /// `panel` draws a user's panel (`Dialog::panel`) at an alpha.
    pub fn draw(
        &mut self,
        cv: &mut Canvas,
        now: f64,
        panel: &mut dyn FnMut(&mut Canvas, i32, f32),
    ) {
        if self.cur.is_none() && self.fading.is_empty() {
            return;
        }
        self.layout((cv.w, cv.h));
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let vw = w / r;
        // under the cursor
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        let quad = |cv: &mut Canvas,
                    img: &Arc<Image>,
                    x: f32,
                    y: f32,
                    qw: f32,
                    qh: f32,
                    tint: [f32; 3],
                    alpha: f32| {
            if alpha > 0.0 {
                cv.cmds.push(Cmd::Sprite {
                    img: img.clone(),
                    cx: x + qw / 2.0,
                    cy: y + qh / 2.0,
                    w: qw,
                    h: qh,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint,
                    alpha,
                    additive: false,
                })
            }
        };
        for s in self.fading.iter().chain(self.cur.iter()) {
            let base = prog(now, s.at, 300.0) * s.close_k(None, now);
            cv.rect(0.0, 0.0, w, h, [0.0; 3], 240.0 / 255.0 * base, false);
            let Some((_, title, labels)) = &s.text else {
                continue;
            };
            if let Some(t) = title {
                quad(
                    cv,
                    t,
                    (2.0 * r).round(),
                    (2.0 * r).round(),
                    t.w as f32,
                    t.h as f32,
                    [1.0; 3],
                    base,
                )
            }
            if let Some(id) = s.d.panel {
                panel(cv, id, base)
            }
            if let Some((img, sc)) = &s.d.image {
                let (iw, ih) = (img.w as f32 / sc * 0.625 * r, img.h as f32 / sc * 0.625 * r);
                quad(
                    cv,
                    img,
                    w / 2.0 - iw / 2.0,
                    (240.0 - 60.0) * r - ih / 2.0,
                    iw,
                    ih,
                    [1.0; 3],
                    base,
                );
            }
            let top = s.top(r);
            for (i, o) in s.d.opts.iter().enumerate() {
                let a = s.entry_alpha(i, now) * s.close_k(Some(i), now);
                if a <= 0.0 {
                    continue;
                }
                let (x, y) = (
                    crate::half_width_scaled(vw) - 230.0 + s.offset().0 + s.dx(i, now),
                    top + 50.0 * i as f32,
                );
                let tint = button_tint(o.colour, s.hover[i], s.flash[i], now);
                if let Some(caps) = &self.caps {
                    draw_button(cv, caps, x, y, tint, a, r)
                }
                if let Some(Some(l)) = labels.get(i) {
                    let (lw, lh) = (l.w as f32, l.h as f32);
                    quad(
                        cv,
                        l,
                        ((x + 230.0) * r - lw / 2.0).round(),
                        ((y + 20.0) * r - lh / 2.0).round(),
                        lw,
                        lh,
                        [1.0; 3],
                        a,
                    );
                }
            }
        }
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_offset_shrinks_below_14_pt() {
        assert_eq!(
            (
                shadow_offset(20.0),
                shadow_offset(14.0),
                shadow_offset(10.5),
                shadow_offset(5.0)
            ),
            (1.0, 1.0, 0.75, 0.5)
        );
        // one lit pixel at (1, 1) of a 4 × 4 image: a whole-pixel shift moves it, a half-pixel one splits it over four
        let mut cov = vec![0u8; 16];
        cov[5] = 255;
        assert_eq!(shifted(&cov, 4, 4, 2, 2, 1.0, 1.0), 1.0);
        assert_eq!(shifted(&cov, 4, 4, 0, 2, -1.0, 1.0), 1.0);
        for (x, y) in [(1, 1), (2, 1), (1, 2), (2, 2)] {
            assert_eq!(shifted(&cov, 4, 4, x, y, 0.5, 0.5), 0.25)
        }
    }

    fn bare() -> Dialogs {
        Dialogs {
            queue: VecDeque::new(),
            cur: None,
            fading: vec![],
            caps: None,
            light: None,
            regular: None,
        }
    }

    #[test]
    fn queue_keys_and_clicks() {
        let mut d = bare();
        let size = (640, 480);
        d.show(
            Dialog::new("")
                .opt("a", GRAY, Some("a"))
                .opt("b", GRAY, None),
        );
        d.show(Dialog::new("").opt("c", GRAY, Some("c")));
        // not during gameplay
        assert_eq!(
            d.update(0.0, (0.0, 0.0), (false, false), &[], size, true).1,
            None
        );
        assert!(d.cur.is_none() && d.active());
        d.update(0.0, (0.0, 0.0), (false, false), &[], size, false);
        // option 1 is at y 0..40, centred 460 wide; the entry slide is over after 800 ms
        // clicks on the release, within 10 units of the press
        assert_eq!(
            d.update(1000.0, (320.0, 20.0), (true, false), &[], size, false)
                .1,
            None
        );
        assert_eq!(
            d.update(1001.0, (325.0, 25.0), (false, true), &[], size, false)
                .1,
            Some("a")
        );
        // the next one opens on the next update; Esc closes it without a pick
        d.update(1002.0, (0.0, 0.0), (false, false), &[], size, false);
        assert_eq!(
            d.update(1003.0, (0.0, 0.0), (false, false), &['\x1b'], size, false)
                .1,
            None
        );
        assert!(!d.active());
        d.show(
            Dialog::new("")
                .opt("x", GRAY, None)
                .opt("y", GRAY, Some("y")),
        );
        d.update(2000.0, (0.0, 0.0), (false, false), &[], size, false);
        assert_eq!(
            d.update(2001.0, (0.0, 0.0), (false, false), &['2'], size, false)
                .1,
            Some("y")
        );
        assert_eq!(out_bounce(1.0), 1.0);
    }
}
