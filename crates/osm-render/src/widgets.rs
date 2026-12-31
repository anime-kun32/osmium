//! Stable's small UI controls outside the options panel: pCheckbox, pDropdown, and the text they draw. All in virtual units (480 high).
use crate::draw::{Canvas, Cmd};
use crate::options::{drop_row_motion, rrect, RAD};
use crate::skinned::{ease_out, sprite, Sp};
use osm_assets::{Image, Resources, SkinLookup};
use std::{collections::HashMap, sync::Arc};

const PINK: [u8; 3] = [236, 117, 140];
const DARK_PINK: [u8; 3] = [187, 17, 119];
const GRAY: [u8; 3] = [128, 128, 128];

/// pText images at stable sizes (pt = size·H/768; Aller Light from 20 pt, Aller Bold for bold text), cached; FontAwesome glyphs.
pub(crate) struct Texts {
    regular: Option<fontdue::Font>,
    light: Option<fontdue::Font>,
    bold: Option<fontdue::Font>,
    awesome: Option<fontdue::Font>,
    cache: HashMap<(String, u32, u8), Option<Arc<Image>>>,
}

impl Texts {
    pub(crate) fn new(res: &[&Resources]) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        Self {
            regular: font("Aller"),
            light: font("Aller_Lt"),
            bold: font("Aller_Bd"),
            awesome: font("FontAwesome"),
            cache: HashMap::new(),
        }
    }

    /// No fonts (a placeholder while the real one is lent out).
    pub(crate) fn empty() -> Self {
        Self {
            regular: None,
            light: None,
            bold: None,
            awesome: None,
            cache: HashMap::new(),
        }
    }
    pub(crate) fn len(&self) -> usize {
        self.cache.len()
    }

    /// `style`: 0 regular (Aller Light from 20 pt), 1 bold, 2 FontAwesome, 3 Aller at any size (pButton labels); `shadow`: pText's shadow (effect 1).
    pub(crate) fn img(
        &mut self,
        s: &str,
        size: f32,
        style: u8,
        shadow: bool,
        h: f32,
    ) -> Option<Arc<Image>> {
        self.img_wrapped(s, size, style, shadow, h, None)
    }

    /// `img` wrapped to `max` virtual units.
    pub(crate) fn img_wrapped(
        &mut self,
        s: &str,
        size: f32,
        style: u8,
        shadow: bool,
        h: f32,
        max: Option<f32>,
    ) -> Option<Arc<Image>> {
        self.img_aligned(s, size, style, shadow, h, max, false)
    }

    /// `img_wrapped`, its lines centred (`centre`).
    pub(crate) fn img_aligned(
        &mut self,
        s: &str,
        size: f32,
        style: u8,
        shadow: bool,
        h: f32,
        max: Option<f32>,
        centre: bool,
    ) -> Option<Arc<Image>> {
        let pt = size * h / 768.0;
        let key = (
            format!("{s}\u{0}{}", max.unwrap_or(0.0)),
            (pt * 16.0) as u32,
            style | (shadow as u8) << 4 | (centre as u8) << 5,
        );
        if let Some(i) = self.cache.get(&key) {
            return i.clone();
        }
        let f = self.font(style, pt);
        let img = f
            .and_then(|f| {
                crate::select::wrapped_text_aligned(
                    f,
                    s,
                    pt * 4.0 / 3.0,
                    max.map(|m| m * h / 480.0),
                    centre,
                )
            })
            .map(|i| {
                Arc::new(if shadow {
                    crate::dialog::shadowed(&i, pt)
                } else {
                    i
                })
            });
        self.cache.insert(key, img.clone());
        img
    }

    /// Width in virtual units.
    pub(crate) fn width(&mut self, s: &str, size: f32, style: u8, h: f32) -> f32 {
        self.img(s, size, style, false, h)
            .map_or(0.0, |i| i.w as f32 / (h / 480.0))
    }

    fn font(&self, style: u8, pt: f32) -> Option<&fontdue::Font> {
        match style {
            1 => self.bold.as_ref(),
            2 => self.awesome.as_ref(),
            3 => self.regular.as_ref(),
            _ if pt >= 20.0 => self.light.as_ref(),
            _ => self.regular.as_ref(),
        }
        .or(self.regular.as_ref())
    }

    /// The lines `img_wrapped` breaks `s` into at `max` virtual units.
    pub(crate) fn lines(&self, s: &str, size: f32, style: u8, h: f32, max: f32) -> Vec<String> {
        let pt = size * h / 768.0;
        self.font(style, pt).map_or_else(
            || vec![s.to_string()],
            |f| crate::select::wrap_lines(f, s, pt * 4.0 / 3.0, Some(max * h / 480.0)),
        )
    }

    /// The advance of `s` in virtual units (no padding): where a character after it starts, from the text's left edge.
    pub(crate) fn advance(&self, s: &str, size: f32, style: u8, h: f32) -> f32 {
        let pt = size * h / 768.0;
        self.font(style, pt)
            .map_or(0.0, |f| crate::select::width(f, s, pt * 4.0 / 3.0))
            / (h / 480.0)
    }

    /// The bitmap's left padding before the first glyph, virtual units.
    pub(crate) fn pad(size: f32) -> f32 {
        size * 480.0 / 768.0 * 4.0 / 3.0 / 6.0
    }
}

/// An image at virtual (x, y), anchored at (ax, ay) of its size (0 = left / top), tinted.
pub(crate) fn put(
    cv: &mut Canvas,
    img: &Arc<Image>,
    (x, y): (f32, f32),
    (ax, ay): (f32, f32),
    tint: [u8; 3],
    alpha: f32,
) {
    if alpha <= 0.0 {
        return;
    }
    let r = cv.h as f32 / 480.0;
    let (iw, ih) = (img.w as f32, img.h as f32);
    cv.cmds.push(Cmd::Sprite {
        img: img.clone(),
        cx: (x * r - ax * iw).round() + iw / 2.0,
        cy: (y * r - ay * ih).round() + ih / 2.0,
        w: iw,
        h: ih,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: tint.map(|v| v as f32 / 255.0),
        alpha,
        additive: false,
    });
}

/// pCheckbox (size 1): `circle-full` / `circle-empty` (built-in) Centre at +(8, 8), pink; a 15 pt label CentreLeft at +(20, 8); a click
/// (on release) on either toggles it, "check-on" / "check-off"; any status change pops the box (1.2 → 1 checked, 0.8 → 1 unchecked, 350 ms
/// ease out). Disabled: everything grey, no input.
pub(crate) struct Checkbox {
    pub pos: (f32, f32),
    pub label: String,
    pub on: bool,
    pub enabled: bool,
    changed: f64,
    /// the control's size (1 = 15 pt label)
    pub scale: f32,
}

impl Checkbox {
    pub(crate) fn new(pos: (f32, f32), label: String, on: bool) -> Self {
        Self {
            pos,
            label,
            on,
            enabled: true,
            changed: f64::MIN,
            scale: 1.0,
        }
    }
    /// `SetStatusQuietly` (no event, no sound; the pop still runs on a change).
    pub(crate) fn set(&mut self, on: bool, now: f64) {
        if self.on != on {
            (self.on, self.changed) = (on, now)
        }
    }
    /// The box or the label (`label_w` units wide) is under `m`.
    pub(crate) fn hit(&self, m: (f32, f32), label_w: f32) -> bool {
        let k = self.scale;
        // the box stays centred at +(8, 8) at any size; only its scale and the label's x follow the size
        self.enabled
            && (m.1 - (self.pos.1 + 8.0)).abs() <= 8.0 * k
            && ((m.0 - (self.pos.0 + 8.0)).abs() <= 8.0 * k
                || (m.0 >= self.pos.0 + 20.0 * k && m.0 <= self.pos.0 + 20.0 * k + label_w))
    }
    /// A click: toggled, with its sound.
    pub(crate) fn click(&mut self, now: f64, sounds: &mut Vec<&'static str>) {
        self.set(!self.on, now);
        sounds.push(if self.on { "check-on" } else { "check-off" })
    }

    pub(crate) fn draw(
        &self,
        cv: &mut Canvas,
        now: f64,
        boxes: (&Option<Sp>, &Option<Sp>),
        texts: &mut Texts,
        alpha: f32,
    ) {
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let pop = ease_out(((now - self.changed) / 350.0).clamp(0.0, 1.0) as f32);
        let s = if self.on {
            1.2 - 0.2 * pop
        } else {
            0.8 + 0.2 * pop
        };
        let c = if self.enabled { PINK } else { GRAY };
        let k = self.scale;
        if let Some(b) = if self.on { boxes.0 } else { boxes.1 } {
            sprite(
                cv,
                b,
                (self.pos.0 + 8.0) * r,
                (self.pos.1 + 8.0) * r,
                r,
                0.625 * s * k,
                0.0,
                (c[0], c[1], c[2]),
                alpha,
                false,
            )
        }
        if let Some(img) = texts.img(&self.label, 15.0 * k, 0, true, h) {
            put(
                cv,
                &img,
                (self.pos.0 + 20.0 * k, self.pos.1 + 8.0),
                (0.0, 0.5),
                if self.enabled { [255; 3] } else { GRAY },
                alpha,
            )
        }
    }

    /// The built-in box textures.
    pub(crate) fn boxes(skin: &SkinLookup) -> (Option<Sp>, Option<Sp>) {
        let get = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        (get("circle-full"), get("circle-empty"))
    }
}

/// pDropdown: a `width + 2` × 15 header (13 pt text with a shadow, (0,0,0,128), rounded 5; (187,17,119) while hovered; DarkGray when
/// disabled) with a FontAwesome chevron_down 14 pt at (width − 8, 8); clicking it opens the option rows below (12 pt, (0,0,0,240),
/// (187,17,119) + "click-short" while hovered, a black chevron_right 10 pt at (6, 9), the selected one bold; the options panel's row
/// motion) with "select-expand"; picking one closes the list with "click-short-confirm" and reports it; a click anywhere else closes it.
pub(crate) struct Dropdown {
    pub pos: (f32, f32),
    pub width: f32,
    pub opts: Vec<(String, i32)>,
    pub selected: Option<i32>,
    pub header: String,
    pub enabled: bool,
    open: Option<f64>,
    closed: Option<(f64, f64)>,
    hov: Option<usize>,
    head_hov: bool,
    /// the list opens upwards (stable's `reverse`)
    pub reverse: bool,
    /// colour options (stable's options whose value is a colour): per option its colour value (RGBA) and its row's background, which
    /// hovering lightens by 10 % and leaving darkens again (rounding down each way, as stable's); the header takes the picked colour
    /// (black for a transparent one) and lightens / darkens the same way
    pub tags: Vec<Option<[u8; 4]>>,
    pub colours: Vec<Option<[u8; 4]>>,
    head_colour: Option<[u8; 4]>,
}

/// stable's `ColourHelper.Lighten` / `Darken` (RGB × 1.1 / ÷ 1.1, capped, rounded down).
pub(crate) fn lighten(c: [u8; 4], k: f32) -> [u8; 4] {
    [
        (c[0] as f32 * (1.0 + k)).min(255.0) as u8,
        (c[1] as f32 * (1.0 + k)).min(255.0) as u8,
        (c[2] as f32 * (1.0 + k)).min(255.0) as u8,
        c[3],
    ]
}
pub(crate) fn darken(c: [u8; 4], k: f32) -> [u8; 4] {
    [
        (c[0] as f32 / (1.0 + k)) as u8,
        (c[1] as f32 / (1.0 + k)) as u8,
        (c[2] as f32 / (1.0 + k)) as u8,
        c[3],
    ]
}

impl Dropdown {
    pub(crate) fn new(pos: (f32, f32), width: f32) -> Self {
        Self {
            pos,
            width,
            opts: vec![],
            selected: None,
            header: String::new(),
            enabled: true,
            open: None,
            closed: None,
            hov: None,
            head_hov: false,
            reverse: false,
            tags: vec![],
            colours: vec![],
            head_colour: None,
        }
    }
    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }
    pub(crate) fn head_hovered(&self) -> bool {
        self.head_hov
    }
    /// `SetSelected`: the option and the header text.
    pub(crate) fn select(&mut self, v: i32) {
        let Some(k) = self.opts.iter().position(|o| o.1 == v) else {
            return;
        };
        (self.selected, self.header) = (Some(v), self.opts[k].0.clone());
        if let Some(c) = self.tags.get(k).copied().flatten() {
            self.head_colour = Some(if c[3] < 1 { [0, 0, 0, 255] } else { c })
        }
    }
    fn close(&mut self, now: f64) {
        if let Some(t) = self.open.take() {
            self.closed = Some((now, now - t))
        }
        self.hov = None
    }

    fn row(&self, k: usize, now: f64) -> Option<(f32, f32)> {
        let n = self.opts.len();
        let m = match (self.open, self.closed) {
            (Some(t), _) => drop_row_motion(k, n, now - t, None),
            (None, Some((t, age))) => drop_row_motion(k, n, age, Some(now - t)),
            _ => None,
        };
        m.map(|(y, a)| (if self.reverse { -y } else { y }, a))
    }

    fn row_at(&self, m: (f32, f32), now: f64) -> Option<usize> {
        if self.open.is_none() || m.0 < self.pos.0 || m.0 > self.pos.0 + self.width + 2.0 {
            return None;
        }
        (0..self.opts.len()).rev().find(|&k| {
            self.row(k, now).is_some_and(|(oy, _)| {
                let y = self.pos.1 + oy;
                m.1 >= y && m.1 < y + 17.0
            })
        })
    }

    /// One frame: hover and clicks (on press). Returns (the option picked, the click was taken: on the header or while open).
    pub(crate) fn update(
        &mut self,
        now: f64,
        m: (f32, f32),
        press: bool,
        sounds: &mut Vec<&'static str>,
    ) -> (Option<i32>, bool) {
        let on_head = self.enabled
            && m.0 >= self.pos.0
            && m.0 <= self.pos.0 + self.width + 2.0
            && m.1 >= self.pos.1
            && m.1 < self.pos.1 + 15.0;
        let hov = self.row_at(m, now);
        if (on_head && !self.head_hov) || (hov.is_some() && hov != self.hov) {
            sounds.push("click-short")
        }
        // (colour rows and a coloured header lighten while hovered)
        if on_head != self.head_hov {
            if let Some(c) = &mut self.head_colour {
                *c = if on_head {
                    lighten(*c, 0.1)
                } else {
                    darken(*c, 0.1)
                }
            }
        }
        if hov != self.hov {
            for (k, on) in [(self.hov, false), (hov, true)] {
                if let Some(c) = k
                    .and_then(|k| self.colours.get_mut(k))
                    .and_then(|c| c.as_mut())
                {
                    *c = if on {
                        lighten(*c, 0.1)
                    } else {
                        darken(*c, 0.1)
                    }
                }
            }
        }
        (self.head_hov, self.hov) = (on_head, hov);
        if !press {
            return (None, false);
        }
        if let Some(k) = hov {
            self.close(now);
            let v = self.opts[k].1;
            sounds.push("click-short-confirm");
            self.select(v);
            return (Some(v), true);
        }
        if on_head {
            if self.open.is_some() {
                self.close(now)
            } else {
                (self.open, self.closed) = (Some(now), None);
                sounds.push("select-expand")
            }
            return (None, true);
        }
        if self.open.is_some() {
            self.close(now);
            return (None, true);
        }
        (None, false)
    }

    pub(crate) fn draw(&self, cv: &mut Canvas, now: f64, texts: &mut Texts, alpha: f32) {
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let (x, y, w) = (self.pos.0, self.pos.1, self.width);
        let (bg, ba) = if !self.enabled {
            ([169, 169, 169], 1.0)
        } else if let Some(c) = self.head_colour {
            ([c[0], c[1], c[2]], c[3] as f32 / 255.0)
        } else if self.head_hov {
            (DARK_PINK, 1.0)
        } else {
            ([0; 3], 128.0 / 255.0)
        };
        rrect(cv, x, y, x + w + 2.0, y + 15.0, [RAD; 4], bg, ba * alpha, r);
        if let Some(img) = texts.img(&self.header, 13.0, 0, true, h) {
            put(cv, &img, (x, y), (0.0, 0.0), [255; 3], alpha)
        }
        if let Some(img) = texts.img("\u{f078}", 14.0, 2, false, h) {
            put(
                cv,
                &img,
                (x + w - 8.0, y + 8.0),
                (0.5, 0.5),
                [255; 3],
                alpha,
            )
        }
        let n = self.opts.len();
        for (k, (text, v)) in self.opts.iter().enumerate() {
            let Some((oy, fa)) = self.row(k, now) else {
                continue;
            };
            let ry = y + oy;
            let (bg, ba) = if let Some(c) = self.colours.get(k).copied().flatten() {
                ([c[0], c[1], c[2]], c[3] as f32 / 255.0)
            } else if self.hov == Some(k) {
                (DARK_PINK, 1.0)
            } else {
                ([0; 3], 240.0 / 255.0)
            };
            // (the list's far end is round: the last row's bottom, or its top when it opens upwards)
            let (top, bottom) = if self.reverse {
                (k + 1 == n, k == 0)
            } else {
                (k == 0, k + 1 == n)
            };
            let rad = [
                if top { RAD } else { 0.0 },
                if top { RAD } else { 0.0 },
                if bottom { RAD } else { 0.0 },
                if bottom { RAD } else { 0.0 },
            ];
            rrect(
                cv,
                x,
                ry,
                x + w + 2.0,
                ry + 17.0,
                rad,
                bg,
                ba * fa * alpha,
                r,
            );
            let pad = (12.0 * 480.0 / 768.0, 3.0 * 480.0 / 768.0);
            if let Some(img) = texts.img(text, 12.0, (Some(*v) == self.selected) as u8, false, h) {
                put(
                    cv,
                    &img,
                    (x + pad.0, ry + pad.1),
                    (0.0, 0.0),
                    [255; 3],
                    fa * alpha,
                )
            }
            if let Some(img) = texts.img("\u{f054}", 10.0, 2, false, h) {
                put(
                    cv,
                    &img,
                    (x + 6.0, ry + 9.0),
                    (0.5, 0.5),
                    [0; 3],
                    fa * alpha,
                )
            }
        }
    }
}
