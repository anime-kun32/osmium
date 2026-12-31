//! The osu!mania layout dialog (Options > Input > osu!mania layout, a pDialog): pick a key count, then press the key for each column in
//! turn (an arrow points at the column waiting); the keys go into the cfg's saved layouts (`mania::KeyLayouts`). Split layout, the special
//! column's style, its alternate keys, upside down and the judgement line are set from here too; the skin-side ones are written into the
//! skin's skin.ini (the default skin becomes "User" when the dialog opens). All in virtual units (480 high).
use crate::back::BackButton;
use crate::draw::Canvas;
use crate::mania::{
    column_keys, key_type, layout, layout_slots, special_column, KeyLayouts, StageConfig,
};
use crate::options::Options;
use crate::skinned::{ease_out, sprite, Sp};
use crate::widgets::{put, Checkbox, Dropdown, Texts};
use osm_assets::{skin::SkinIni, Resources, SkinLookup};
use osm_beatmap::mania::SpecialStyle;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// One frame of input: mouse in window px, left button held, the first key pressed this frame (XNA name).
pub struct In {
    pub mouse: (f32, f32),
    pub left: bool,
    pub key: Option<&'static str>,
}

/// A column on screen: left x, key colour, key text, and its index among the shown ones (the layout slot it binds).
struct Slot {
    x: f32,
    colour: [u8; 3],
    text: String,
    tag: usize,
}

pub struct ManiaLayout {
    /// opened at; closed at (fading out)
    open: Option<f64>,
    closed: Option<f64>,
    back: BackButton,
    texts: Texts,
    boxes: (Option<Sp>, Option<Sp>),
    key_tex: Option<Sp>,
    arrow_tex: Option<Sp>,
    keys_dd: Dropdown,
    special_dd: Dropdown,
    split: Checkbox,
    alt: Checkbox,
    upside: Checkbox,
    judgement: Checkbox,
    title: String,
    special_names: [String; 3],
    /// key count; the column waiting for its key; the columns shown (None: hidden while binding alternate keys); column width and
    /// the arrow's x tween (from, to, start)
    n: usize,
    binding: usize,
    slots: Vec<Option<Slot>>,
    col_w: f32,
    arrow: (f32, f32, f64),
    /// the skin being edited (its skin.ini, re-read after each save) and the key counts looked at (stable makes a [Mania] for each)
    skin_dir: Option<PathBuf>,
    ini: SkinIni,
    viewed: Vec<usize>,
    prev_left: bool,
    pressed: Option<u8>,
    vw: f32,
    last_t: f64,
    /// the skin.ini was written (the game reloads its skin)
    pub skin_saved: bool,
}

/// "nK", or "n/2K Co-op" for the even counts from 10 (`coop`).
fn key_option_text(i: usize, coop: bool) -> String {
    if !coop || !i.is_multiple_of(2) {
        format!("{i}K")
    } else {
        format!("{}K Co-op", i / 2)
    }
}

/// The next key count: odd counts above 10 are skipped (split layouts only).
fn next_count(i: usize) -> usize {
    let i = i + 1;
    if i > 10 && !i.is_multiple_of(2) {
        i + 1
    } else {
        i
    }
}

const SKY_BLUE: [u8; 3] = [135, 206, 235];

impl ManiaLayout {
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let builtin = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        Self {
            open: None,
            closed: None,
            back: BackButton::new(skin, res, false),
            texts: Texts::new(res),
            boxes: Checkbox::boxes(skin),
            key_tex: builtin("mania-key1D"),
            arrow_tex: builtin("arrow-generic").or_else(|| builtin("play-warningarrow")),
            keys_dd: Dropdown::new((0.0, 0.0), 75.0),
            special_dd: Dropdown::new((0.0, 0.0), 150.0),
            split: Checkbox::new((0.0, 0.0), String::new(), false),
            alt: Checkbox::new((0.0, 0.0), String::new(), false),
            upside: Checkbox::new((0.0, 0.0), String::new(), false),
            judgement: Checkbox::new((0.0, 0.0), String::new(), false),
            title: String::new(),
            special_names: Default::default(),
            n: 4,
            binding: 0,
            slots: vec![],
            col_w: 40.0,
            arrow: (0.0, 0.0, f64::MIN),
            skin_dir: None,
            ini: SkinIni::default(),
            viewed: vec![],
            prev_left: false,
            pressed: None,
            vw: 640.0,
            last_t: f64::NAN,
            skin_saved: false,
        }
    }

    pub fn active(&self) -> bool {
        self.open.is_some() && self.closed.is_none()
    }

    /// Open on the 4K layout for the skin in `skin_dir` (the caller has made the default skin "User" first, like stable).
    pub fn show(
        &mut self,
        now: f64,
        opts: &mut Options,
        skin_dir: Option<PathBuf>,
        (w, h): (usize, usize),
    ) {
        let l = |k: &str| opts.l(k);
        (
            self.open,
            self.closed,
            self.pressed,
            self.last_t,
            self.n,
            self.viewed,
        ) = (Some(now), None, None, f64::NAN, 4, vec![]);
        self.vw = w as f32 / (h as f32 / 480.0);
        self.title = l("Options_TabSkin_CustonKey");
        self.special_names = [
            "Options_ManiaSpecial_Normal",
            "Options_ManiaSpecial_Left",
            "Options_ManiaSpecial_Right",
        ]
        .map(&l);
        self.ini = SkinIni::load(skin_dir.as_deref());
        self.skin_dir = skin_dir;
        // 225 from the 4:3 area's left edge
        let x = 225.0 + (self.vw - 640.0) / 2.0;
        self.keys_dd = Dropdown::new((x + 10.0, 80.0), 75.0);
        let mut i = 1;
        while i <= 18 {
            self.keys_dd
                .opts
                .push((key_option_text(i, i >= 10), i as i32));
            i = next_count(i)
        }
        self.split = Checkbox::new((x + 105.0, 80.0), l("Options_TabSkin_SplitLayout"), false);
        self.special_dd = Dropdown::new((x - 65.0, 300.0), 150.0);
        self.special_dd.opts = (0..3)
            .map(|k| (self.special_names[k].clone(), k as i32))
            .collect();
        self.alt = Checkbox::new(
            (x + 105.0, 300.0),
            l("Options_TabSkin_BindAlternateSpecialKeys"),
            false,
        );
        self.upside = Checkbox::new((x, 335.0), l("Options_TabSkin_UpsiedDown"), false);
        self.judgement = Checkbox::new((x, 370.0), l("Options_TabSkin_ShowJudgement"), false);
        self.select_count(4, now, opts);
    }

    fn close(&mut self, now: f64) {
        self.closed = Some(now)
    }

    /// The key count dropdown's pick (`OnSelect`): alternate keys off (quietly), the count's layout from its defaults.
    fn select_count(&mut self, n: usize, now: f64, opts: &mut Options) {
        self.n = n;
        self.keys_dd.select(n as i32);
        self.alt.set(false, now);
        self.load_keys(true, now, opts);
    }

    fn stage(&self) -> StageConfig {
        StageConfig::new(&self.ini, self.n)
    }

    /// Split stages: the skin's choice, else the checkbox (or, for a fresh count, 10+ keys); one key never splits.
    fn split_now(&self, sc: &StageConfig) -> bool {
        self.n > 1 && sc.split_from_skin.unwrap_or(self.split.on)
    }

    /// `LoadKeys`: the columns of the current count with their keys, the controls set from the skin.
    fn load_keys(&mut self, set_default_split: bool, now: f64, opts: &Options) {
        self.binding = 0;
        if !self.viewed.contains(&self.n) {
            self.viewed.push(self.n)
        }
        let sc = self.stage();
        let from_skin = if self.n <= 1 {
            None
        } else {
            sc.split_from_skin
        };
        self.split.enabled = self.n > 1 && from_skin.is_none();
        let chosen = if set_default_split {
            self.n >= 10
        } else {
            self.split.on
        };
        let split = self.n > 1 && from_skin.unwrap_or(chosen);
        self.split.set(split, now);
        self.keys_dd.header = key_option_text(self.n, split);
        let lay = layout(&sc, split, self.vw);
        let main = &lay.stages[0];
        self.special_dd.enabled = main.count > 4 && main.count.is_multiple_of(2);
        self.special_dd.select(match main.special {
            SpecialStyle::Left => 1,
            SpecialStyle::Right => 2,
            SpecialStyle::None => 0,
        });
        self.alt.enabled = main.special != SpecialStyle::None;
        if main.special == SpecialStyle::None {
            self.alt.set(false, now)
        }
        self.judgement.set(sc.judgement_line, now);
        self.upside.set(sc.upside_down, now);
        // 40 wide (a split adds one column of space), shrunk to fit the screen, centred
        let extra = split as u8 as f32;
        let total = (self.n as f32 + extra) * 40.0;
        let scale = (self.vw / total).min(1.0);
        self.col_w = 40.0 * scale;
        let mut x = (self.vw - total * scale) / 2.0;
        let keys = column_keys(&opts.cfg, &sc, &lay, split);
        let specials: Vec<usize> = lay
            .stages
            .iter()
            .map(|st| (st.first as i32 + special_column(st)) as usize)
            .collect();
        self.slots.clear();
        let mut tag = 0;
        for i in 0..self.n {
            let shown = !self.alt.on || specials.contains(&i);
            if shown {
                let st = lay
                    .stages
                    .iter()
                    .find(|s| (s.first..s.first + s.count).contains(&i))
                    .unwrap_or(main);
                let colour = match key_type(st, i) {
                    1 => [250, 170, 212],
                    2 => [247, 236, 0],
                    _ => [255; 3],
                };
                if tag == 0 {
                    self.binding = i;
                    self.arrow = (x + self.col_w / 2.0, x + self.col_w / 2.0, f64::MIN)
                }
                self.slots.push(Some(Slot {
                    x,
                    colour,
                    text: Self::key_text(&keys[i], self.alt.on),
                    tag,
                }));
                tag += 1;
            } else {
                self.slots.push(None)
            }
            x += self.col_w
                + if i + 1 == main.count {
                    self.col_w * extra
                } else {
                    0.0
                };
        }
    }

    fn key_text(keys: &[&str], alt: bool) -> String {
        crate::bindings::display(keys.get(alt as usize).copied().unwrap_or(""))
    }

    /// `ProcessKey`: the key into the waiting column's slot of the selected layout (a new one, holding the keys in use, when the defaults
    /// were in use), then on to the next column; after the last, the next key count.
    fn process_key(
        &mut self,
        key: &'static str,
        now: f64,
        opts: &mut Options,
        sounds: &mut Vec<&'static str>,
    ) {
        let sc = self.stage();
        let split = self.split_now(&sc);
        let lay = layout(&sc, split, self.vw);
        let mut kl = KeyLayouts::load(&opts.cfg, self.n, split);
        if kl.selected < 0 {
            kl.insert_current(layout_slots(
                &column_keys(&opts.cfg, &sc, &lay, split),
                &lay,
                split,
            ))
        }
        let Some(Some(slot)) = self.slots.get(self.binding) else {
            return;
        };
        kl.set(
            if self.alt.on {
                self.n + slot.tag
            } else {
                slot.tag
            },
            Some(key),
        );
        kl.save(&mut opts.cfg);
        let keys = column_keys(&opts.cfg, &sc, &lay, split);
        for (i, s) in self.slots.iter_mut().enumerate() {
            if let Some(s) = s {
                s.text = Self::key_text(&keys[i], self.alt.on)
            }
        }
        self.binding += 1;
        while self.binding < self.n && self.slots[self.binding].is_none() {
            self.binding += 1
        }
        if self.binding >= self.n {
            let next = next_count(self.n);
            sounds.push("click-short-confirm");
            self.select_count(if next > 18 { 1 } else { next }, now, opts);
        } else if let Some(Some(s)) = self.slots.get(self.binding) {
            let from = self.arrow_x(now);
            self.arrow = (from, s.x + self.col_w / 2.0, now);
        }
    }

    fn arrow_x(&self, now: f64) -> f32 {
        let (a, b, t) = self.arrow;
        a + (b - a) * ease_out(((now - t) / 300.0).clamp(0.0, 1.0) as f32)
    }

    /// `SkinManager.SaveSkin`: the skin.ini with this count's special style / upside down / judgement line (and a [Mania] for every count
    /// looked at), read back afterwards.
    fn save_skin(&mut self) {
        let Some(dir) = self.skin_dir.clone() else {
            return;
        };
        let path = dir.join("skin.ini");
        let old = std::fs::read(&path)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let style =
            ["None", "Left", "Right"][self.special_dd.selected.unwrap_or(0).clamp(0, 2) as usize];
        let bool_same = |want: bool| {
            move |v: &str| {
                v.trim()
                    .to_ascii_lowercase()
                    .parse::<bool>()
                    .ok()
                    .or_else(|| v.trim().parse::<i32>().ok().map(|n| n != 0))
                    == Some(want)
            }
        };
        let style_same = |v: &str| {
            ["none", "left", "right"]
                .iter()
                .position(|n| n.eq_ignore_ascii_case(v.trim()))
                .map(|i| i as i32)
                .or_else(|| v.trim().parse().ok())
                == Some(self.special_dd.selected.unwrap_or(0))
        };
        let (up, judge) = (bool_same(self.upside.on), bool_same(self.judgement.on));
        use osm_assets::skin::ManiaChange;
        let changes = [
            ManiaChange {
                keys: self.n,
                key: "SpecialStyle",
                value: style.into(),
                default: "None",
                same: &style_same,
            },
            ManiaChange {
                keys: self.n,
                key: "JudgementLine",
                value: (self.judgement.on as u8).to_string(),
                default: "1",
                same: &judge,
            },
            ManiaChange {
                keys: self.n,
                key: "UpsideDown",
                value: (self.upside.on as u8).to_string(),
                default: "0",
                same: &up,
            },
        ];
        let text = osm_assets::skin::save_ini(old.as_deref(), &self.viewed, &changes);
        let tmp = path.with_extension("ini.tmp");
        if std::fs::write(&tmp, text)
            .and_then(|_| std::fs::rename(&tmp, &path))
            .is_ok()
        {
            self.ini = SkinIni::load(Some(&dir));
            self.skin_saved = true;
        }
    }

    /// One frame; returns the sounds to play.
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
        self.last_t = now;
        let r = h as f32 / 480.0;
        self.vw = w as f32 / r;
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        let (press, release) = (i.left && !self.prev_left, !i.left && self.prev_left);
        self.prev_left = i.left;
        match i.key {
            Some("Escape") => {
                self.close(now);
                return sounds;
            }
            Some(k) => self.process_key(k, now, opts, &mut sounds),
            None => {}
        }
        let (_, back) = self.back.update(now, m, press, None, &mut sounds);
        if back {
            self.close(now);
            return sounds;
        }
        // the dropdowns take clicks first (an open list covers what is below it)
        let (picked, took) =
            self.keys_dd
                .update(now, m, press && !self.special_dd.is_open(), &mut sounds);
        if let Some(v) = picked {
            self.select_count(v as usize, now, opts)
        }
        let (style, took2) = self.special_dd.update(
            now,
            m,
            press && !took && !self.keys_dd.is_open(),
            &mut sounds,
        );
        if let Some(v) = style {
            // the skin's special style for this count, saved, the layout again
            self.special_dd.select(v);
            self.save_skin();
            self.load_keys(false, now, opts);
        }
        if took || took2 {
            return sounds;
        }
        let h = h as f32;
        let hit = |c: &Checkbox, t: &mut Texts| {
            let lw = t.width(&c.label, 15.0, 0, h);
            c.hit(m, lw)
        };
        let which = [
            hit(&self.split, &mut self.texts),
            hit(&self.alt, &mut self.texts),
            hit(&self.upside, &mut self.texts),
            hit(&self.judgement, &mut self.texts),
        ]
        .iter()
        .position(|&b| b)
        .map(|k| k as u8);
        if press {
            self.pressed = which
        }
        if release && self.pressed.take().is_some_and(|k| Some(k) == which) {
            match which {
                Some(0) => {
                    self.split.click(now, &mut sounds);
                    self.load_keys(false, now, opts)
                }
                Some(1) => {
                    self.alt.click(now, &mut sounds);
                    self.load_keys(false, now, opts)
                }
                Some(2) => {
                    self.upside.click(now, &mut sounds);
                    self.save_skin()
                }
                Some(3) => {
                    self.judgement.click(now, &mut sounds);
                    self.save_skin()
                }
                _ => {}
            }
        }
        sounds
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        let Some(at) = self.open else { return };
        let h = cv.h as f32;
        let r = h / 480.0;
        let close = self
            .closed
            .map_or(1.0, |t| 1.0 - ((now - t) / 120.0).clamp(0.0, 1.0) as f32);
        let a = ((now - at) / 300.0).clamp(0.0, 1.0) as f32 * close;
        if a <= 0.0 {
            return;
        }
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        // pDialog: (0,0,0,240) over the screen, the title 24 pt (shadowed) at (2, 2), wrapped to the width − 2
        cv.rect(0.0, 0.0, cv.w as f32, h, [0.0; 3], 240.0 / 255.0 * a, false);
        let title = self.title.clone();
        let vw = cv.w as f32 / r;
        if let Some(img) = self
            .texts
            .img_wrapped(&title, 24.0, 0, true, h, Some(vw - 2.0))
        {
            put(cv, &img, (2.0, 2.0), (0.0, 0.0), [255; 3], a)
        }
        // columns: `mania-key1D` TopLeft at (x, 192), × (1.3·scale, 1.3), in the key colour; the key 14·scale pt (bordered) centred at y 232
        let scale = self.col_w / 40.0;
        for s in self.slots.iter().flatten() {
            if let Some(k) = &self.key_tex {
                let (kw, kh) = (
                    k.img.w as f32 / k.scale as f32 * 0.625 * 1.3 * scale,
                    k.img.h as f32 / k.scale as f32 * 0.625 * 1.3,
                );
                cv.cmds.push(crate::draw::Cmd::Sprite {
                    img: k.img.clone(),
                    cx: (s.x + kw / 2.0) * r,
                    cy: (192.0 + kh / 2.0) * r,
                    w: kw * r,
                    h: kh * r,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: s.colour.map(|v| v as f32 / 255.0),
                    alpha: a,
                    additive: false,
                });
            }
        }
        // the arrow: `arrow-generic` (else `play-warningarrow`), CentreLeft at (x, 100) turned to point down, sky blue
        if let Some(t) = &self.arrow_tex {
            let len = t.img.w as f32 / t.scale as f32 * 0.625;
            sprite(
                cv,
                t,
                self.arrow_x(now) * r,
                (100.0 + len / 2.0) * r,
                r,
                0.625,
                std::f32::consts::FRAC_PI_2,
                (SKY_BLUE[0], SKY_BLUE[1], SKY_BLUE[2]),
                a,
                false,
            );
        }
        let size = (14.0 * scale).round().max(1.0);
        let texts: Vec<(String, f32)> = self
            .slots
            .iter()
            .flatten()
            .map(|s| (s.text.clone(), s.x + self.col_w / 2.0))
            .collect();
        for (t, x) in texts {
            if let Some(img) = self.texts.img(&t, size, 0, false, h) {
                put(
                    cv,
                    &Arc::new(crate::notice::bordered(&img, size * h / 768.0)),
                    (x, 232.0),
                    (0.5, 0.5),
                    [255; 3],
                    a,
                )
            }
        }
        for c in [&self.split, &self.alt, &self.upside, &self.judgement] {
            c.draw(cv, now, (&self.boxes.0, &self.boxes.1), &mut self.texts, a)
        }
        self.special_dd.draw(cv, now, &mut self.texts, a);
        self.keys_dd.draw(cv, now, &mut self.texts, a);
        self.back.draw(cv, now, a);
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }

    /// The skin folder being edited.
    pub fn skin_dir(&self) -> Option<&Path> {
        self.skin_dir.as_deref()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn key_counts_and_names() {
        let mut v = vec![];
        let mut i = 1;
        while i <= 18 {
            v.push(super::key_option_text(i, i >= 10));
            i = super::next_count(i)
        }
        assert_eq!(
            v,
            [
                "1K", "2K", "3K", "4K", "5K", "6K", "7K", "8K", "9K", "5K Co-op", "6K Co-op",
                "7K Co-op", "8K Co-op", "9K Co-op"
            ]
        );
        assert_eq!(super::key_option_text(4, true), "2K Co-op");
    }
}
