//! The key bindings dialog (a pDialog opened by Options > Input > Key Bindings, which closes the panel).
//! Look (640×480 virtual units): pDialog's (0,0,0,240) backdrop and "Key Bindings" title (24, shadowed, at (2,2)) fading in over 300 ms, the
//! back button, and a scroll area (Rectangle(110, 30, 420, 420), the options panel's scroll physics) with one 402×17 row per `Bindings` value:
//! section headers size 16 yellow-green centred on black, bindings size 14 white on black with a LightGray border (hovered: black on gray),
//! their key at x 300 (100×15, size 12, gold on (0,0,0,160), centred), and "Reset all bindings" last (white on black, red while hovered).
//! A binding row clicks on release and waits for a key: (0,0,0,220) over the screen, its name size 40 orange at y 120, "Press a key…" size 40
//! white at y 240 and the conflicts notice size 30 light yellow at y 360 (both fading in over 200 ms). Esc cancels the wait, any other key
//! binds it (refused when it is the other osu! click key); Esc / Enter otherwise close the dialog.
//! Box borders are 2·H/768 px inside the box, coloured LightGray × the text colour; texts sit at the top of their box (checked against a
//! 2559×1439 stable screenshot).
//! shortcut: the scroll area does not drag-scroll.
use crate::{
    back::BackButton,
    bindings::{self, Bindings, LIST},
    dialog::shadowed,
    draw::{Canvas, Cmd},
    options::{Options, Scroll},
    select::wrapped_text,
    skinned::ease_out,
};
use osm_assets::{Image, Resources, SkinLookup};
use std::{collections::HashMap, sync::Arc};

const ROW: f32 = 17.0;
/// rows: `Bindings` values 1..70 (headers included), then the reset row
const RESET: usize = LIST.len();
const GRAY: [u8; 3] = [128, 128, 128];
const LIGHT_GRAY: [u8; 3] = [211, 211, 211];

/// One frame of input: mouse in window px, left button held, wheel notches (+ = up), the first key pressed this frame (XNA name).
pub struct In {
    pub mouse: (f32, f32),
    pub left: bool,
    pub wheel: f32,
    pub key: Option<&'static str>,
}

pub struct KeyBindings {
    /// opened at; closed at (fading out)
    open: Option<f64>,
    closed: Option<f64>,
    /// binding waiting for a key, since
    waiting: Option<(usize, f64)>,
    scroll: Scroll,
    hover: Option<usize>,
    pressed: Option<(usize, (f32, f32))>,
    prev_left: bool,
    last_t: f64,
    back: BackButton,
    regular: Option<fontdue::Font>,
    light: Option<fontdue::Font>,
    text: HashMap<(String, u32), Arc<Image>>,
}

impl KeyBindings {
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        Self {
            open: None,
            closed: None,
            waiting: None,
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            hover: None,
            pressed: None,
            prev_left: false,
            last_t: f64::NAN,
            back: BackButton::new(skin, res, false),
            regular: font("Aller"),
            light: font("Aller_Lt"),
            text: HashMap::new(),
        }
    }

    /// Open (the dialog takes all input while open).
    pub fn show(&mut self, now: f64) {
        (
            self.open,
            self.closed,
            self.waiting,
            self.hover,
            self.pressed,
            self.last_t,
        ) = (Some(now), None, None, None, None, f64::NAN);
        self.scroll = Scroll {
            pos: 0.0,
            vel: 0.0,
            decay: -0.98,
            max: 0.0,
        };
    }
    pub fn active(&self) -> bool {
        self.open.is_some() && self.closed.is_none()
    }

    fn close(&mut self, now: f64) {
        self.closed = Some(now);
        self.waiting = None
    }

    /// rows' x and the area's top-left x in virtual units
    fn x0(w: usize, h: usize) -> f32 {
        w as f32 / (h as f32 / 480.0) / 2.0 - 210.0
    }

    /// The row under the mouse (virtual), if it can be clicked.
    fn row_at(&self, (mx, my): (f32, f32), x0: f32) -> Option<usize> {
        if mx < x0 || mx >= x0 + 402.0 || !(30.0..450.0).contains(&my) {
            return None;
        }
        let i = ((my - 30.0 + self.scroll.pos) / ROW).floor() as isize + 1;
        (i >= 1 && (i as usize) <= RESET)
            .then_some(i as usize)
            .filter(|&i| i == RESET || !LIST[i].1.starts_with('_'))
    }

    /// One frame; returns the sounds to play (the back button's).
    pub fn update(
        &mut self,
        now: f64,
        i: &In,
        (w, h): (usize, usize),
        opts: &mut Options,
    ) -> Vec<&'static str> {
        let mut sounds = vec![];
        if self.closed.is_some_and(|t| now - t >= 300.0) {
            self.open = None;
            self.closed = None
        }
        if !self.active() {
            return sounds;
        }
        let dt = if self.last_t.is_nan() {
            0.0
        } else {
            (now - self.last_t) as f32
        };
        self.last_t = now;
        let r = h as f32 / 480.0;
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        let press = i.left && !self.prev_left;
        let release = !i.left && self.prev_left;
        self.prev_left = i.left;
        if let Some((b, _)) = self.waiting {
            match i.key {
                Some("Escape") => self.waiting = None,
                // The two click keys never share a key
                Some(k)
                    if !(b == bindings::OSM_LEFT && opts.binds.key(bindings::OSM_RIGHT) == k
                        || b == bindings::OSM_RIGHT && opts.binds.key(bindings::OSM_LEFT) == k) =>
                {
                    opts.binds.set(b, k);
                    opts.binds.save(&mut opts.cfg);
                    self.waiting = None;
                }
                _ => {}
            }
        } else if matches!(i.key, Some("Escape" | "Enter")) {
            self.close(now);
            return sounds;
        }
        let (_, back) = self.back.update(now, m, press, None, &mut sounds);
        if back {
            self.close(now);
            return sounds;
        }
        let x0 = Self::x0(w, h);
        self.scroll.max = ((RESET as f32) * ROW - 420.0).max(0.0);
        let inside = m.0 >= x0 && m.0 < x0 + 420.0 && (30.0..450.0).contains(&m.1);
        if inside && i.wheel != 0.0 && !crate::click::held() {
            // (not while a press on a clickable is held, as stable's scroll areas)
            if self.scroll.vel * i.wheel > 0.0 {
                self.scroll.vel = 0.0
            }
            let to = self.scroll.target() - 100.0 * i.wheel;
            self.scroll.go(to, 0.0);
        }
        self.scroll.step(dt);
        self.hover = self.row_at(m, x0);
        // the reset row clicks on press, binding rows on release
        if press && self.hover == Some(RESET) {
            crate::click::landed();
            opts.binds = Bindings::defaults();
            opts.binds.save(&mut opts.cfg);
            self.scroll.go(0.0, -0.99);
        } else if press {
            self.pressed = self.hover.map(|b| (b, m));
            if self.pressed.is_some() {
                crate::click::landed()
            }
        }
        if release {
            // click on release: the pressed row, if the mouse moved < 10 units, wherever it is now
            if let Some((b, _)) = self
                .pressed
                .take()
                .filter(|&(b, p)| b != RESET && (p.0 - m.0).hypot(p.1 - m.1) < 10.0)
            {
                self.waiting = Some((b, now))
            }
        }
        sounds
    }

    /// Text at stable size `size` (pt = size·H/768, Aller Light from 20 pt), cached.
    fn img(&mut self, s: &str, size: f32, h: f32) -> Option<Arc<Image>> {
        let pt = size * h / 768.0;
        let key = (s.to_string(), (pt * 16.0) as u32);
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let f = if pt < 20.0 {
            &self.regular
        } else {
            &self.light
        };
        let i = Arc::new(wrapped_text(f.as_ref()?, s, pt * 4.0 / 3.0, None)?);
        self.text.insert(key, i.clone());
        Some(i)
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64, opts: &Options) {
        let Some(at) = self.open else { return };
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let close = self
            .closed
            .map_or(1.0, |t| 1.0 - ((now - t) / 120.0).clamp(0.0, 1.0) as f32);
        let a = ((now - at) / 300.0).clamp(0.0, 1.0) as f32 * close;
        if a <= 0.0 {
            return;
        }
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        let col = |c: [u8; 3]| c.map(|v| v as f32 / 255.0);
        let put = |cv: &mut Canvas, img: &Arc<Image>, x: f32, y: f32, tint: [u8; 3], alpha: f32| {
            let (iw, ih) = (img.w as f32, img.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: x.round() + iw / 2.0,
                cy: y.round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: col(tint),
                alpha,
                additive: false,
            })
        };
        // a box with its text at the top (left-aligned or centred); the border (2·H/768 px inside the box) is LightGray × the text's
        // creation colour `base` (white rows: (211,211,211), gold keys: (211,178,0)); hover recolours the text, not the border (stable screenshots)
        let bt = 2.0 * 480.0 / 768.0;
        let boxed = |cv: &mut Canvas,
                     img: Option<Arc<Image>>,
                     [x, y, bw, bh]: [f32; 4],
                     bg: [u8; 3],
                     bg_a: f32,
                     fg: [u8; 3],
                     base: [u8; 3],
                     border: bool,
                     centre: bool| {
            cv.rect(
                x * r,
                y * r,
                (x + bw) * r,
                (y + bh) * r,
                bg.map(f32::from),
                bg_a * a,
                false,
            );
            let bc: [f32; 3] =
                std::array::from_fn(|i| LIGHT_GRAY[i] as f32 * base[i] as f32 / 255.0);
            if border {
                for (x0, y0, x1, y1) in [
                    (x, y, x + bw, y + bt),
                    (x, y + bh - bt, x + bw, y + bh),
                    (x, y + bt, x + bt, y + bh - bt),
                    (x + bw - bt, y + bt, x + bw, y + bh - bt),
                ] {
                    cv.rect(x0 * r, y0 * r, x1 * r, y1 * r, bc, a, false)
                }
            }
            if let Some(t) = img {
                put(
                    cv,
                    &t,
                    if centre {
                        (x + bw / 2.0) * r - t.w as f32 / 2.0
                    } else {
                        (x + 2.0) * r
                    },
                    y * r,
                    fg,
                    a,
                )
            }
        };
        cv.rect(0.0, 0.0, w, h, [0.0; 3], 240.0 / 255.0 * a, false);
        if let Some(t) = self
            .img(&opts.l("Options_Input_KeyBindings"), 24.0, h)
            .map(|t| Arc::new(shadowed(&t, 24.0 * h / 768.0)))
        {
            put(cv, &t, 2.0 * r, 2.0 * r, [255; 3], a)
        }
        let x0 = Self::x0(cv.w, cv.h);
        let from = cv.cmds.len();
        for row in 1..=RESET {
            let y = 30.0 + (row - 1) as f32 * ROW - self.scroll.pos;
            if y + ROW < 30.0 || y > 450.0 {
                continue;
            }
            let hov = self.hover == Some(row);
            if row == RESET {
                let t = self.img(&opts.l("Options_ResetAllBindings"), 14.0, h);
                boxed(
                    cv,
                    t,
                    [x0, y, 402.0, ROW],
                    if hov { [255, 0, 0] } else { [0; 3] },
                    1.0,
                    [255; 3],
                    [255; 3],
                    true,
                    true,
                );
            } else if let Some(name) = LIST[row].1.strip_prefix('_') {
                let t = self.img(name, 16.0, h);
                boxed(
                    cv,
                    t,
                    [x0, y, 402.0, ROW],
                    [0; 3],
                    1.0,
                    [154, 205, 50],
                    [154, 205, 50],
                    false,
                    true,
                );
            } else {
                let t = self.img(LIST[row].1, 14.0, h);
                boxed(
                    cv,
                    t,
                    [x0, y, 402.0, ROW],
                    if hov { GRAY } else { [0; 3] },
                    1.0,
                    if hov { [0; 3] } else { [255; 3] },
                    [255; 3],
                    true,
                    false,
                );
                let k = self.img(&bindings::display(opts.binds.key(row)), 12.0, h);
                boxed(
                    cv,
                    k,
                    [x0 + 300.0, y + 1.0, 100.0, 15.0],
                    [0; 3],
                    160.0 / 255.0,
                    [255, 215, 0],
                    [255, 215, 0],
                    true,
                    true,
                );
            }
        }
        clip_y(&mut cv.cmds[from..], 30.0 * r, 450.0 * r);
        self.back.draw(cv, now, a);
        if let Some((b, since)) = self.waiting {
            cv.rect(0.0, 0.0, w, h, [0.0; 3], 220.0 / 255.0 * a, false);
            let fade = ease_out(((now - since) / 200.0) as f32) * a;
            for (s, size, y, c, alpha) in [
                (LIST[b].1.to_string(), 40.0, 120.0, [255, 165, 0], a),
                (
                    opts.l("OptionsBindKey_ChangeBinding"),
                    40.0,
                    240.0,
                    [255; 3],
                    fade,
                ),
                (
                    opts.l("OptionsBindKey_ConflictsWarning"),
                    30.0,
                    360.0,
                    [255, 255, 224],
                    fade,
                ),
            ] {
                if let Some(t) = self.img(&s, size, h) {
                    put(
                        cv,
                        &t,
                        crate::half_width_scaled(w / r) * r - t.w as f32 / 2.0,
                        y * r - t.h as f32 / 2.0,
                        c,
                        alpha,
                    )
                }
            }
        }
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

/// Trim axis-aligned quads / rectangles to y ∈ [y0, y1] (the scroll area's mask).
pub(crate) fn clip_y(cmds: &mut [Cmd], y0: f32, y1: f32) {
    for c in cmds.iter_mut() {
        match c {
            Cmd::Sprite {
                cy,
                h,
                uv,
                alpha,
                ang,
                ..
            } if *ang == 0.0 => {
                let (t, b) = (*cy - *h / 2.0, *cy + *h / 2.0);
                let (nt, nb) = (t.max(y0), b.min(y1));
                if nb <= nt {
                    *alpha = 0.0;
                    continue;
                }
                let dv = uv[3] - uv[1];
                (uv[1], uv[3]) = (uv[1] + dv * (nt - t) / *h, uv[1] + dv * (nb - t) / *h);
                (*cy, *h) = ((nt + nb) / 2.0, nb - nt);
            }
            Cmd::Tris { pts, .. } => {
                for p in pts.iter_mut() {
                    p.1 = p.1.clamp(y0, y1)
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_wait_bind() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: false,
        };
        let mut o = Options::new(std::path::Path::new("/nonexistent"), &skin, &[]);
        let mut k = KeyBindings::new(&skin, &[]);
        k.show(0.0);
        // 640×480: the "Right Click" row (3) is at y 30 + 2·17
        let mouse = (300.0, 30.0 + 2.5 * ROW);
        let mut t = 0.0;
        let mut step =
            |k: &mut KeyBindings, o: &mut Options, left: bool, key: Option<&'static str>| {
                t += 16.0;
                k.update(
                    t,
                    &In {
                        mouse,
                        left,
                        wheel: 0.0,
                        key,
                    },
                    (640, 480),
                    o,
                );
            };
        step(&mut k, &mut o, true, None);
        step(&mut k, &mut o, false, None);
        assert_eq!(k.waiting.map(|w| w.0), Some(bindings::OSM_RIGHT));
        // the left click's key is refused, Esc cancels, then a key binds
        step(&mut k, &mut o, false, Some("Z"));
        assert_eq!(
            (k.waiting.is_some(), o.binds.key(bindings::OSM_RIGHT)),
            (true, "X")
        );
        step(&mut k, &mut o, false, Some("Escape"));
        assert!(k.waiting.is_none() && k.active());
        step(&mut k, &mut o, true, None);
        step(&mut k, &mut o, false, None);
        step(&mut k, &mut o, false, Some("OemPeriod"));
        assert_eq!(
            (o.binds.key(bindings::OSM_RIGHT), o.cfg.str("keyOsuRight")),
            ("OemPeriod", Some("OemPeriod"))
        );
        step(&mut k, &mut o, false, Some("Escape"));
        assert!(!k.active());
    }
}
