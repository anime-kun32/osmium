//! Volume overlay, ported from stable's container and knob (see NOTES "Volume overlay").
//! Three knobs anchored to the bottom-right corner (field 14: virtual offsets from the corner, sprites at 0.625 × h/480): master (57,57) at
//! scale 1, effect (115,75) and music (87.5,110) at 0.5; each = `volume-circle-bg`, `volume-circle-bg-max` (only at 100 %), the
//! `sh_CircularProgressBar` ring (rasterised on the CPU here), a percentage and a name label, over `volume-background-gradient`.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{sprite, Sp};
use osm_assets::{Image, Resources, SkinLookup};
use osm_audio::{EFFECT, MASTER, MUSIC, VOLUME};
use std::{
    collections::HashMap,
    sync::{atomic::Ordering::Relaxed, Arc},
};

/// stable's OsuModes as far as the overlay cares: `Select` stands for every mode that is neither Menu nor Play (ranking too).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Menu,
    Select,
    Play,
    /// the editor: its own wheel and key handlers sit above the overlay's priority and take everything, Alt or not
    Edit,
}

/// What the overlay took this frame, so the screen underneath ignores it.
#[derive(Default, Debug, PartialEq)]
pub struct Taken {
    pub keys: bool,
    pub mouse: bool,
    /// the wheel changed the volume (stable's handler consumes it)
    pub wheel: bool,
}

/// One frame of input. `mouse` in window px, `buttons` bit 0 = left, bit 1 = right (either clicks); `wheel` in notches (+ = up);
/// keys: (pressed this frame, auto-repeats) for Up, Down, Left, Right.
#[derive(Default)]
pub struct In {
    pub mouse: (f32, f32),
    pub buttons: i32,
    pub wheel: f32,
    pub alt: bool,
    pub keys: [(bool, usize); 4],
    pub size: (usize, usize),
    /// the Player is paused
    pub paused: bool,
    /// stable's Player.Playing: an active play (not paused, failed, in a break, ...); the knobs ignore the mouse then
    pub playing: bool,
    /// actively playing with Left or Right bound as a play key: the arrows don't switch knobs
    pub arrows_play: bool,
    /// a dialog is open (stable's ActiveDialog, e.g. the menu's Jump To): only Alt or a hovered knob reach the volume
    pub dialog: bool,
}

/// stable easing ids: 0 none, 1 out (quad), 25 out-elastic (osu!framework's table)
fn ease(e: u8, x: f32) -> f32 {
    match e {
        1 => 1.0 - (1.0 - x) * (1.0 - x),
        25 => 2f32.powf(-10.0 * x) * ((x - 0.075) * std::f32::consts::TAU / 0.3).sin() + 1.0,
        _ => x,
    }
}

/// A transform started from the current value (stable's FadeTo / ScaleTo).
#[derive(Clone, Copy)]
struct Tw {
    from: f32,
    to: f32,
    t0: f64,
    dur: f64,
    e: u8,
}

impl Tw {
    fn new(v: f32) -> Self {
        Self {
            from: v,
            to: v,
            t0: 0.0,
            dur: 0.0,
            e: 0,
        }
    }
    fn at(&self, t: f64) -> f32 {
        if t >= self.t0 + self.dur {
            self.to
        } else if t <= self.t0 {
            self.from
        } else {
            self.from + (self.to - self.from) * ease(self.e, ((t - self.t0) / self.dur) as f32)
        }
    }
    fn go(&mut self, to: f32, dur: f64, e: u8, now: f64) {
        *self = Self {
            from: self.at(now),
            to,
            t0: now,
            dur,
            e,
        }
    }
}

struct Knob {
    ch: usize,
    name: &'static str,
    pos: (f32, f32),
    off: (f32, f32),
    scale: f32,
    shown: bool,
    last: f64,
    sel: bool,
    /// bg alpha / scale (the max glow and ring follow the scale), bg colour alpha (255 selected, 80 not)
    bg_a: Tw,
    bg_s: Tw,
    col_a: Tw,
    max_a: Tw,
    max_bypass: bool,
    txt_a: Tw,
    txt_s: Tw,
    lab_a: Tw,
    /// ring value shown (eases toward the volume), percentage text
    prog: f32,
    text: String,
}

impl Knob {
    fn new(
        ch: usize,
        name: &'static str,
        pos: (f32, f32),
        off: (f32, f32),
        scale: f32,
        sel: bool,
    ) -> Self {
        // sprites start at scale 1 and alpha 0; the ctor's selection call only sets the colour
        Self {
            ch,
            name,
            pos,
            off,
            scale,
            shown: false,
            last: f64::MIN,
            sel,
            bg_a: Tw::new(0.0),
            bg_s: Tw::new(1.0),
            col_a: Tw::new(if sel { 1.0 } else { 80.0 / 255.0 }),
            max_a: Tw::new(0.0),
            max_bypass: false,
            txt_a: Tw::new(0.0),
            txt_s: Tw::new(1.0),
            lab_a: Tw::new(0.0),
            prog: 0.0,
            text: String::new(),
        }
    }
    fn vol(&self) -> i32 {
        VOLUME[self.ch].load(Relaxed)
    }
    fn k(&self) -> f32 {
        (if self.sel { 1.0 } else { 0.95 }) * self.scale
    }

    fn show(&mut self, on: bool, now: f64) {
        if on {
            self.last = now
        }
        if on == self.shown {
            return;
        }
        self.shown = on;
        let k = self.k();
        if on {
            self.bg_a.go(1.0, 80.0, 0, now);
            self.max_a.go(1.0, 80.0, 0, now);
            self.bg_s.go(k, 600.0, 25, now);
            self.txt_a.go(1.0, 150.0, 0, now);
            self.txt_s.go(k, 600.0, 25, now);
            self.max_bypass = self.vol() != 100;
            self.lab_a.go(1.0, 250.0, 0, now);
        } else {
            self.bg_a.go(0.0, 200.0, 0, now);
            self.max_a.go(0.0, 200.0, 0, now);
            self.bg_s.go(0.6 * k, 1000.0, 1, now);
            self.txt_a.go(0.0, 50.0, 0, now);
            self.txt_s.go(0.6 * k, 1000.0, 1, now);
            self.lab_a.go(0.0, 250.0, 0, now);
        }
        self.prog = 0.0;
    }

    fn select(&mut self, on: bool, now: f64) {
        if on == self.sel {
            return;
        }
        self.sel = on;
        self.col_a
            .go(if on { 1.0 } else { 80.0 / 255.0 }, 100.0, 0, now);
        if self.shown {
            let k = self.k();
            self.bg_s.go(k, 600.0, 25, now);
            self.txt_s.go(k, 600.0, 25, now)
        }
    }

    /// The `sliderbar` pitch to play, if the request differs from the current value.
    fn set(&mut self, v: i32, now: f64) -> Option<f32> {
        let old = self.vol();
        if v == old {
            return None;
        }
        self.show(true, now);
        let new = v.clamp(0, 100);
        VOLUME[self.ch].store(new, Relaxed);
        if new == 100 {
            self.max_bypass = false;
            self.max_a.go(1.0, 150.0, 0, now)
        } else {
            self.max_a.go(0.0, 150.0, 0, now)
        }
        Some(1.1 - (0.5 - new as f32 / 100.0) * 0.15 * if new != old { 1.0 } else { 4.0 })
    }

    fn update(&mut self, now: f64, dt: f64) {
        if self.shown && now - self.last > 1000.0 {
            self.show(false, now)
        }
        if self.shown {
            if self.bg_a.at(now) > 0.98 {
                let target = self.vol() as f32 / 100.0;
                let d = self.prog - target;
                self.prog = if d.abs() < 1e-4 {
                    target
                } else {
                    (target + d * 0.99f32.powf(dt as f32)).clamp(0.0, 1.0)
                };
                self.text = format!("{}%", (self.prog * 100.0).round());
            }
        } else if self.txt_a.at(now) == 0.0 {
            self.text.clear()
        }
    }

    /// Screen centre and the bg's half size (px) — stable's hover box is the sprite rectangle.
    fn rect(&self, (w, h): (usize, usize), bg: &Sp, now: f64) -> ((f32, f32), f32) {
        let r = h as f32 / 480.0;
        (
            (w as f32 - self.pos.0 * r, h as f32 - self.pos.1 * r),
            bg.img.w as f32 / bg.scale as f32 * 0.625 * r * self.bg_s.at(now) / 2.0,
        )
    }
}

struct VolSprites {
    bg: Sp,
    max: Sp,
    grad: Sp,
}

pub struct Volume {
    knobs: [Knob; 3],
    cur: usize,
    rep: usize,
    wheel_acc: f32,
    drag: Option<(usize, f32)>,
    hover: Option<usize>,
    prev_left: bool,
    last_t: f64,
    last_tick: f64,
    sp: Option<VolSprites>,
    /// Aller, Aller Light
    fonts: [Option<fontdue::Font>; 2],
    text: HashMap<(String, u32), Arc<Image>>,
    /// per knob: the last ring rasterised (its radii and value), redrawn only when they change
    rings: [Option<([u32; 4], Arc<Image>)>; 3],
    /// stable's MouseDisableWheel: no wheel volume during play
    pub wheel_disabled: bool,
    /// this frame's `In::dialog`
    dialog: bool,
}

/// knob order (Left / Right cycle through it)
const EFF: usize = 0;
const MAS: usize = 1;

impl Volume {
    fn sprites(skin: &SkinLookup) -> Option<VolSprites> {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        Some(VolSprites {
            bg: get("volume-circle-bg")?,
            max: get("volume-circle-bg-max")?,
            grad: get("volume-background-gradient")?,
        })
    }
    /// The skin changed: its sprites, keeping the state.
    pub fn reskin(&mut self, skin: &SkinLookup) {
        self.sp = Self::sprites(skin)
    }
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let sp = Self::sprites(skin);
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let fonts = [font("Aller"), font("Aller_Lt")];
        Self {
            knobs: [
                Knob::new(EFFECT, "effect", (115.0, 75.0), (0.0, 0.0), 0.5, false),
                Knob::new(MASTER, "master", (57.0, 57.0), (5.0, 20.0), 1.0, true),
                Knob::new(MUSIC, "music", (87.5, 110.0), (0.0, 0.0), 0.5, false),
            ],
            cur: MAS,
            rep: 0,
            wheel_acc: 0.0,
            drag: None,
            hover: None,
            prev_left: false,
            last_t: 0.0,
            last_tick: f64::MIN,
            sp,
            fonts,
            text: HashMap::new(),
            rings: Default::default(),
            wheel_disabled: false,
            dialog: false,
        }
    }

    /// Show all knobs (selecting master if they were hidden); true if they were already shown.
    fn show_all(&mut self, now: f64) -> bool {
        let was = self.knobs[MAS].shown;
        if !was {
            self.select(MAS, now)
        }
        for k in &mut self.knobs {
            k.show(true, now)
        }
        was
    }

    fn select(&mut self, i: usize, now: f64) {
        if self.cur == i {
            return;
        }
        self.knobs[self.cur].select(false, now);
        self.cur = i;
        self.knobs[i].select(true, now);
        self.show_all(now);
    }

    /// Volume input allowed in this mode (stable's `ValidInCurrentMode`): Alt held or a knob hovered (stable's `Visible` is the hover, not
    /// the overlay being shown), else (no dialog open) only in the menu and in play (MouseDisableWheel off). Elsewhere the screen gets the
    /// wheel / arrows.
    fn allowed(&self, mode: Mode, alt: bool) -> bool {
        mode != Mode::Edit
            && (alt
                || self.hover.is_some()
                || !self.dialog
                    && (mode == Mode::Menu || (mode == Mode::Play && !self.wheel_disabled)))
    }

    /// The first step only shows the overlay.
    fn step(&mut self, d: i32, now: f64, mode: Mode, alt: bool, ticks: &mut Vec<f32>) -> bool {
        if !self.allowed(mode, alt) {
            return false;
        }
        if self.show_all(now) {
            let k = &mut self.knobs[self.cur];
            ticks.extend(k.set(k.vol() + d, now))
        }
        true
    }

    /// Advance to `now` (ms, any monotonic clock). Returns the `sliderbar` pitches to play and what input was taken.
    /// The knob under the mouse (window px), if the knobs take input (not while actively playing; a paused Player counts as not
    /// playing). A hovered knob has the wheel before any other layer sees it (stable's `Highest` input target).
    pub fn knob_at(
        &self,
        now: f64,
        mouse: (f32, f32),
        size: (usize, usize),
        playing: bool,
        paused: bool,
    ) -> Option<usize> {
        let sp = self.sp.as_ref().filter(|_| !playing || paused)?;
        (0..3).find(|&k| {
            let ((cx, cy), r) = self.knobs[k].rect(size, &sp.bg, now);
            self.knobs[k].shown && (mouse.0 - cx).abs() <= r && (mouse.1 - cy).abs() <= r
        })
    }

    pub fn update(&mut self, now: f64, mode: Mode, i: &In) -> (Vec<f32>, Taken) {
        let dt = (now - self.last_t).clamp(0.0, 100.0);
        self.last_t = now;
        let (mut ticks, mut taken) = (vec![], Taken::default());
        self.dialog = i.dialog;
        // this frame's hover first: stable updates hovering before it hands out the frame's wheel
        let input = self.sp.is_some() && (!i.playing || i.paused);
        let over = if input {
            self.knob_at(now, i.mouse, i.size, i.playing, i.paused)
        } else {
            None
        };
        if let Some(k) = over.filter(|_| over != self.hover) {
            self.select(k, now)
        }
        self.hover = over;
        // wheel: one ±5 step per notch
        self.wheel_acc += i.wheel;
        taken.wheel = i.wheel != 0.0 && self.allowed(mode, i.alt);
        while self.wheel_acc.abs() >= 1.0 {
            let d = self.wheel_acc.signum();
            self.wheel_acc -= d;
            self.step(5 * d as i32, now, mode, i.alt, &mut ticks);
        }
        // keys: a press acts at once, auto-repeat after 4 repeat events; a paused Player needs Alt (the pause menu takes the arrows)
        if self.allowed(mode, i.alt) && (mode != Mode::Play || i.alt || !i.paused) {
            for (k, &(pressed, reps)) in i.keys.iter().enumerate() {
                let mut acts = pressed as usize;
                if pressed {
                    self.rep = 0
                }
                for _ in 0..reps {
                    self.rep += 1;
                    if self.rep >= 4 {
                        acts += 1
                    }
                }
                if (pressed || reps > 0) && (k < 2 || (self.knobs[MAS].shown && !i.arrows_play)) {
                    taken.keys = true
                }
                for _ in 0..acts {
                    match k {
                        0 | 1 => {
                            self.step(if k == 0 { 5 } else { -5 }, now, mode, i.alt, &mut ticks);
                        }
                        _ if i.arrows_play => {}
                        _ if self.knobs[MAS].shown => {
                            let n = self.knobs.len();
                            self.select((self.cur + if k == 2 { n - 1 } else { 1 }) % n, now)
                        }
                        _ => {}
                    }
                }
            }
        }
        // mouse (the bg sprites take input unless actively playing; a paused Player counts as not playing): hover selects, a click starts a vertical drag of that knob
        let left = i.buttons & 3 != 0;
        if input {
            // a hovered knob is the top-most input target: the screen under it gets no hover or clicks
            taken.mouse |= over.is_some();
            if left && !self.prev_left {
                if let Some(k) = over {
                    self.drag = Some((k, i.mouse.1));
                    crate::click::landed()
                }
            }
        }
        if !left {
            self.drag = None
        }
        if let Some((k, y0)) = self.drag {
            taken.mouse = true;
            self.show_all(now);
            let d = y0 - i.mouse.1;
            if d.abs() >= 1.0 {
                let kn = &mut self.knobs[k];
                ticks.extend(kn.set(kn.vol() + d.round() as i32, now));
                self.drag = Some((k, i.mouse.1))
            }
        }
        self.prev_left = left;
        for k in &mut self.knobs {
            k.update(now, dt)
        }
        // the sample is played at most every 50 ms
        let ticks = match ticks.last() {
            Some(&p) if now - self.last_tick > 50.0 => {
                self.last_tick = now;
                vec![p]
            }
            _ => vec![],
        };
        (ticks, taken)
    }

    /// Draw over `cv` (screen px; the canvas size is the window size).
    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        let Some(sp) = self.sp.take() else { return };
        // under the cursor (stable's cursor is the topmost layer)
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        self.draw_with(cv, now, &sp);
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
        self.sp = Some(sp);
    }

    fn draw_with(&mut self, cv: &mut Canvas, now: f64, sp: &VolSprites) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let k = 0.625 * r;
        // gradient: BottomRight origin at the corner, alpha = master bg alpha
        let ga = self.knobs[MAS].bg_a.at(now);
        let (gw, gh) = (
            sp.grad.img.w as f32 / sp.grad.scale as f32 * k,
            sp.grad.img.h as f32 / sp.grad.scale as f32 * k,
        );
        sprite(
            cv,
            &sp.grad,
            w - gw / 2.0,
            h - gh / 2.0,
            r,
            0.625,
            0.0,
            (255, 255, 255),
            ga,
            false,
        );
        for &i in &[MAS, EFF, 2] {
            let kn = &self.knobs[i];
            let (a, s) = (kn.bg_a.at(now), kn.bg_s.at(now));
            let (cx, cy) = (w - kn.pos.0 * r, h - kn.pos.1 * r);
            sprite(
                cv,
                &sp.bg,
                cx,
                cy,
                r,
                0.625 * s,
                0.0,
                (255, 255, 255),
                a * kn.col_a.at(now),
                false,
            );
            if !kn.max_bypass {
                sprite(
                    cv,
                    &sp.max,
                    cx,
                    cy,
                    r,
                    0.625 * s,
                    0.0,
                    (255, 255, 255),
                    kn.max_a.at(now),
                    false,
                )
            }
            let ra = a.powi(8);
            if ra > 0.0 {
                let (ro, th, gw) = (
                    50.0 * s * h / 768.0,
                    8.0 * s * h / 768.0,
                    10.0 * s * h / 768.0,
                );
                let key = [ro.to_bits(), th.to_bits(), gw.to_bits(), kn.prog.to_bits()];
                // the alpha goes in the tint (additive, opaque texture: the same as baking it in), so a resting ring is drawn once
                let ring = match &self.rings[i] {
                    Some((k, img)) if *k == key => img.clone(),
                    _ => {
                        let img = Arc::new(ring_image(ro, th, gw, kn.prog, 1.0));
                        self.rings[i] = Some((key, img.clone()));
                        img
                    }
                };
                let (iw, ih) = (ring.w as f32, ring.h as f32);
                cv.cmds.push(Cmd::Sprite {
                    img: ring,
                    cx: cx.round(),
                    cy: cy.round(),
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [ra; 3],
                    alpha: 1.0,
                    additive: true,
                });
            }
            let (text, ta, ts, la) = (
                kn.text.clone(),
                kn.txt_a.at(now),
                kn.txt_s.at(now),
                kn.lab_a.at(now),
            );
            let (name, lx, ly) = (
                kn.name,
                w - (kn.pos.0 + 36.0 * kn.scale - kn.off.0) * r,
                h - (kn.pos.1 - kn.off.1) * r,
            );
            // pTexts (14 / 12): drawn once at their size and scaled as sprites (the percentage with its knob)
            if let Some(img) = self.text_img(&text, 14.0, h) {
                text_sprite(cv, img, cx, cy, 0.5, ts, ta)
            }
            if let Some(img) = self.text_img(name, 12.0, h) {
                text_sprite(cv, img, lx, ly, 1.0, 1.0, la)
            }
        }
    }

    /// A white pText of `size` at window height `h`: pt = size · H/768, px = pt · 4/3, Aller Light from 20 pt (Aller below), with
    /// the default text shadow.
    fn text_img(&mut self, s: &str, size: f32, h: f32) -> Option<Arc<Image>> {
        let pt = size * h / 768.0;
        if s.is_empty() || pt < 1.0 {
            return None;
        }
        let key = (s.to_string(), (pt * 4.0) as u32);
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let img = Arc::new(crate::select::gdi_text(
            self.fonts[(pt >= 20.0) as usize].as_ref()?,
            s,
            pt * 4.0 / 3.0,
            true,
        )?);
        self.text.insert(key, img.clone());
        Some(img)
    }
}

/// Text image scaled by `k` whose anchor (fraction `ax` of its width: 0.5 centre, 1 right) and vertical centre sit at (x, y).
fn text_sprite(cv: &mut Canvas, img: Arc<Image>, x: f32, y: f32, ax: f32, k: f32, alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let (iw, ih) = (img.w as f32 * k, img.h as f32 * k);
    cv.cmds.push(Cmd::Sprite {
        img,
        cx: (x - iw * ax).round() + iw / 2.0,
        cy: (y - ih / 2.0).round() + ih / 2.0,
        w: iw,
        h: ih,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0; 3],
        alpha,
        additive: false,
    });
}

/// `sh_CircularProgressBar_fs` (One/One blend) evaluated per pixel into an opaque image to be added: outer radius `ro`, ring thickness `th`,
/// glow width `gw` (px), progress `p` filled clockwise from 12 o'clock, overall alpha `a`. Colours: foreground white, background (54,72,78), glow (17,136,170).
fn ring_image(ro: f32, th: f32, gw: f32, p: f32, a: f32) -> Image {
    use std::f32::consts::{PI, TAU};
    // GLSL smoothstep; its clamp is min(max(t, 0), 1), which turns the NaN of equal edges (0 % volume: 0 / 0 where the angle is exactly π)
    // into 0 like the GPU does, where `f32::clamp` would keep NaN (a black line at 12 o'clock)
    #[allow(clippy::manual_clamp)]
    // `max`/`min` turn a NaN into the lower bound, `clamp` would keep it (0/0 when e0 == e1)
    let ss = |e0: f32, e1: f32, x: f32| {
        let t = ((x - e0) / (e1 - e0)).max(0.0).min(1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let ri = ro.min((ro - th).max(0.0));
    let (rog, rig) = (ro + gw, ri - gw);
    let p = p.min(1.0);
    let n = (2.0 * rog).ceil() as usize + 2;
    let c = n as f32 / 2.0;
    let mut rgba = vec![0u8; n * n * 4];
    let start = (0.5 - p) * TAU;
    let reduction = ss(PI, PI - 0.3, start);
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let dist = dx.hypot(dy);
            let ring = ss(ri, ri + 1.0, dist) * ss(ro, ro - 1.0, dist);
            let glow = ss(rig, ri, dist) * (1.0 - ring).clamp(0.0, 1.0) * ss(rog, ro, dist);
            // GLSL atan(x, y): 0 straight down (screen y grows down), ±π at the top
            let ang = dx.atan2(dy);
            let active = ss(start - reduction * 0.05, start, ang);
            let mut ga = ss(start - 0.3, start + 0.3, ang).max(ss(-PI + 0.3, -PI - 0.3, ang))
                * reduction
                * ss(PI + 0.15, PI - 0.15, ang);
            ga += (1.0 - ga).max(0.0) * ss(0.9, 1.0, p);
            let gk = glow * (ga + (1.0 - ga) * 0.2);
            let px = &mut rgba[(y * n + x) * 4..][..4];
            for (j, (fg, bg, gl)) in [
                (255.0, 54.0, 17.0),
                (255.0, 72.0, 136.0),
                (255.0, 78.0, 170.0),
            ]
            .into_iter()
            .enumerate()
            {
                px[j] = ((ring * (active * fg + (1.0 - active) * bg) + gk * gl) * a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            px[3] = 255;
        }
    }
    Image {
        w: n as u32,
        h: n as u32,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elastic_and_tween() {
        assert_eq!(ease(25, 0.0), 0.0);
        assert!((ease(25, 1.0) - 1.0).abs() < 1e-3);
        assert!(ease(25, 0.2) > 1.0, "overshoots");
        let mut t = Tw::new(0.0);
        t.go(1.0, 100.0, 0, 0.0);
        assert_eq!(t.at(50.0), 0.5);
        t.go(0.0, 100.0, 0, 50.0); // from the current value
        assert_eq!(t.at(100.0), 0.25);
    }

    #[test]
    fn ring_fills_clockwise_from_top() {
        let img = ring_image(40.0, 8.0, 10.0, 0.25, 1.0);
        let n = img.w as usize;
        let px = |x: usize, y: usize| img.rgba[(y * n + x) * 4];
        let c = n / 2;
        assert_eq!(px(c + 25, c - 25), 255, "top-right quarter = foreground");
        assert_eq!(px(c - 25, c + 25), 54, "bottom-left = ring background");
        assert_eq!(px(c, c), 0, "hole");
    }

    #[test]
    fn released_alt_gives_the_wheel_back_to_song_select() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut v = Volume::new(&skin, &[]);
        let at = |wheel: f32, alt: bool| In {
            wheel,
            alt,
            size: (640, 480),
            ..Default::default()
        };
        // Alt + wheel: shows the overlay, then steps the volume (taken from the carousel)
        assert!(v.update(0.0, Mode::Select, &at(1.0, true)).1.wheel);
        assert!(v.update(16.0, Mode::Select, &at(1.0, true)).1.wheel);
        assert!(v.knobs[MAS].shown);
        // Alt released, overlay still up and no knob hovered: the wheel is song select's again
        assert!(!v.update(32.0, Mode::Select, &at(1.0, false)).1.wheel);
        // the menu always takes it, unless a dialog (Jump To) is open and Alt isn't held
        assert!(v.update(48.0, Mode::Menu, &at(1.0, false)).1.wheel);
        assert!(
            !v.update(
                64.0,
                Mode::Menu,
                &In {
                    dialog: true,
                    ..at(1.0, false)
                }
            )
            .1
            .wheel
        );
        assert!(
            v.update(
                80.0,
                Mode::Menu,
                &In {
                    dialog: true,
                    ..at(1.0, true)
                }
            )
            .1
            .wheel
        );
    }

    #[test]
    fn empty_ring_has_no_seam_at_the_top() {
        let img = ring_image(40.0, 8.0, 10.0, 0.0, 1.0);
        let n = img.w as usize;
        let c = n / 2;
        // the ring band straight above the centre: the background colour (54, 72, 78), not the black of a NaN
        for x in c - 2..c + 2 {
            assert_eq!(img.rgba[((c - 36) * n + x) * 4], 54, "x {x}")
        }
    }

    #[test]
    fn knob_value_and_pitch() {
        // own channel slot so parallel tests in osm-audio are unaffected: this test only reads back what it wrote
        let mut k = Knob::new(MUSIC, "music", (0.0, 0.0), (0.0, 0.0), 0.5, false);
        VOLUME[MUSIC].store(50, Relaxed);
        assert_eq!(k.set(55, 0.0), Some(1.1 - (0.5 - 0.55) * 0.15));
        assert!(k.shown);
        VOLUME[MUSIC].store(100, Relaxed);
        assert_eq!(
            k.set(105, 0.0),
            Some(1.1 - (0.5 - 1.0) * 0.15 * 4.0),
            "clamped: 4x pitch step"
        );
        assert_eq!(VOLUME[MUSIC].load(Relaxed), 100);
        k.update(1001.0, 16.0);
        assert!(!k.shown, "hides 1 s after the last change");
        VOLUME[MUSIC].store(80, Relaxed);
    }
}
