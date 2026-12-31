//! The offset wizard (Options > Audio > Offset wizard, a screen of its own in stable): the current song plays while tick marks scroll
//! from right to left across a centre line, each crossing it on a beat, where a metronome ticks; the universal offset is turned until the
//! ticks match the music (wheel or Up / Down, Shift for 5). Checkboxes tick twice per beat, or every other beat (on the offbeat with
//! "tick on the other beat"). All in virtual units (480 high), on the game clock (wall ms).
use crate::back::BackButton;
use crate::draw::{Canvas, Cmd};
use crate::skinned::{ease_out, sprite, Sp, Sprites};
use osm_assets::{Image, Resources, SkinLookup};
use std::{collections::HashMap, sync::Arc};

const PINK: [u8; 3] = [236, 117, 140];
const YELLOW_GREEN: [f32; 3] = [154.0, 205.0, 50.0];

/// A pCheckbox: `circle-full` / `circle-empty` (built-in, pink, Centre at +(8, 8)) and a 15 pt label at +(20, 8) (CentreLeft); clicking
/// either toggles it with "check-on" / "check-off" and a scale pop (1.2 → 1 checked, 0.8 → 1 unchecked, 350 ms ease out).
struct Check {
    pos: (f32, f32),
    label: String,
    on: bool,
    shown: bool,
    changed: f64,
}

/// What a frame of the wizard did: sounds to play, the offset change (ms), Back clicked.
pub struct Out {
    pub sounds: Vec<&'static str>,
    pub offset: i32,
    pub back: bool,
}

/// One frame's input: mouse (window px), left pressed / released this frame, wheel notches, Up / Down presses (with Shift), Escape, and
/// the music: (song time since the timing point in effect, its beat length) on stable's audio clock (None: no timing yet).
/// `held`: the raw mouse buttons held (the cursor expands on any, before input reaches a screen); `press` / `release`: the screen's left button.
pub struct In {
    pub mouse: (f32, f32),
    pub held: i32,
    pub press: bool,
    pub release: bool,
    pub wheel: f32,
    pub up: usize,
    pub down: usize,
    pub shift: bool,
    pub escape: bool,
    pub sync: Option<(f64, f64)>,
}

pub struct OffsetWizard {
    /// cfg MenuParallax: the background follows the mouse
    pub parallax: bool,
    back: BackButton,
    tick: Option<Sp>,
    box_on: Option<Sp>,
    box_off: Option<Sp>,
    fonts: [Option<fontdue::Font>; 3],
    text: HashMap<(String, u32, bool, u32), Option<Arc<Image>>>,
    l: Box<dyn Fn(&str) -> String>,
    /// the menu background and its darkness (eased to 0.4 like any screen but the menu)
    bg: Option<Arc<Image>>,
    dark: f32,
    half: Check,
    double: Check,
    other: Check,
    /// scrolling marks (game ms created), the centre line's last flash, the offset text's flash
    lines: Vec<(f64, Option<f64>)>,
    flash: f64,
    offset_flash: f64,
    /// stable's counters: half beats seen by the metronome / by the mark spawner; a mark exists (when the first came); the metronome
    /// is held after a checkbox change until the marks catch up; mark travel time and lead (ms); half a beat (ms)
    beat: i64,
    spawned: i64,
    line_made: Option<f64>,
    hold_ticks: bool,
    total: f64,
    before: f64,
    half_beat: f64,
    prev: (f64, (f32, f32)),
    pressed: Option<u8>,
    inputs: Vec<osm_beatmap::judge::Input>,
    /// the universal offset as shown (set by the caller)
    pub offset_text: String,
}

impl OffsetWizard {
    /// The skin changed: its sprites, keeping the screen's state.
    pub fn reskin(&mut self, skin: &SkinLookup, res: &[&Resources]) {
        self.back = BackButton::new(skin, res, true);
        self.tick = skin.find("options-offset-tick").map(|f| Sp {
            img: Arc::new(f.img),
            scale: f.scale,
        });
    }
    pub fn new(
        skin: &SkinLookup,
        res: &[&Resources],
        l: impl Fn(&str) -> String + 'static,
        bg: Option<(Arc<Image>, f32)>,
    ) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let builtin = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let l = move |k: &str| l(k).replace("\\n", "\n");
        let check = |pos, key: &str, shown| Check {
            pos,
            label: l(key),
            on: false,
            shown,
            changed: f64::MIN,
        };
        let (bg, dark) = bg.map_or((None, 0.4), |(b, d)| (Some(b), d));
        Self {
            parallax: true,
            back: BackButton::new(skin, res, true),
            tick: get("options-offset-tick"),
            box_on: builtin("circle-full"),
            box_off: builtin("circle-empty"),
            fonts: [font("Aller"), font("Aller_Bd"), font("Aller_Lt")],
            text: HashMap::new(),
            half: check((50.0, 60.0), "OptionsOffsetWizard_HalfTick", true),
            double: check((150.0, 60.0), "OptionsOffsetWizard_DoubleTick", true),
            other: check((50.0, 80.0), "OptionsOffsetWizard_TickOther", false),
            l: Box::new(l),
            bg,
            dark,
            lines: vec![],
            flash: f64::MIN,
            offset_flash: f64::MIN,
            beat: 0,
            spawned: 0,
            line_made: None,
            hold_ticks: false,
            total: 0.0,
            before: 0.0,
            half_beat: 0.0,
            prev: (f64::NAN, (0.0, 0.0)),
            pressed: None,
            inputs: vec![],
            offset_text: String::new(),
        }
    }

    /// Ticks per half beat: every other one by default, every one with double ticks, every fourth with half ticks (offset by two with
    /// "tick on the other beat").
    fn active(&self, count: i64) -> bool {
        let every = if self.double.on {
            1
        } else if self.half.on {
            4
        } else {
            2
        };
        count.rem_euclid(every) == if self.half.on && self.other.on { 2 } else { 0 }
    }

    /// A checkbox change: marks fade out, the metronome waits for the next mark.
    fn restart(&mut self, now: f64) {
        for l in &mut self.lines {
            if l.1.is_none() {
                l.1 = Some(now)
            }
        }
        (self.line_made, self.hold_ticks) = (None, true);
    }

    /// The beatmap changed (or the music went back): counters and timings start over.
    pub fn reset(&mut self) {
        (
            self.beat,
            self.spawned,
            self.half_beat,
            self.before,
            self.total,
        ) = (0, 0, 0.0, 0.0, 0.0);
        self.restart(f64::MIN)
    }

    pub fn update(
        &mut self,
        now: f64,
        i: &In,
        (w, h): (usize, usize),
        beat: Option<(i64, f64)>,
    ) -> Out {
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        let mut out = Out {
            sounds: vec![],
            offset: 0,
            back: false,
        };
        let dtf = if self.prev.0.is_nan() {
            0.0
        } else {
            ((now - self.prev.0) / (1000.0 / 60.0)) as f32
        };
        self.prev = (now, m);
        let d = 0.4 - self.dark;
        self.dark = if d.abs() > 0.001 {
            self.dark + d * dtf.min(1.0) * 0.04
        } else {
            0.4
        };
        self.inputs.push(osm_beatmap::judge::Input {
            t: now as i32,
            x: i.mouse.0,
            y: i.mouse.1,
            keys: i.held,
        });
        self.inputs.retain(|p| p.t >= now as i32 - 1000);
        // the offset: wheel / Up / Down (Shift: 5)
        let step = if i.shift { 5 } else { 1 };
        out.offset = (i.wheel.round() as i32) + (i.up as i32 - i.down as i32) * step;
        if out.offset != 0 {
            self.offset_flash = now
        }
        let (_, back) = self.back.update(now, m, i.press, beat, &mut out.sounds);
        out.back = back || i.escape;
        // checkboxes click on release over the box or the label
        let hit = |c: &Check, o: &Self| {
            c.shown && {
                let lw = o.text_width(&c.label, 15.0, h);
                (m.0 - (c.pos.0 + 8.0)).abs() <= 8.0 && (m.1 - (c.pos.1 + 8.0)).abs() <= 8.0
                    || (m.0 >= c.pos.0 + 20.0
                        && m.0 <= c.pos.0 + 20.0 + lw
                        && (m.1 - (c.pos.1 + 8.0)).abs() <= 8.0)
            }
        };
        let which = [
            hit(&self.half, self),
            hit(&self.double, self),
            hit(&self.other, self),
        ]
        .iter()
        .position(|&b| b)
        .map(|k| k as u8);
        if i.press {
            self.pressed = which;
            if which.is_some() {
                crate::click::landed()
            }
        }
        if i.release {
            if let (Some(k), true) = (self.pressed.take(), true) {
                if which == Some(k) {
                    let c = match k {
                        0 => &mut self.half,
                        1 => &mut self.double,
                        _ => &mut self.other,
                    };
                    c.on = !c.on;
                    c.changed = now;
                    out.sounds.push(if c.on { "check-on" } else { "check-off" });
                    match k {
                        // half ticks show "tick on the other beat" and clear double ticks (quietly); double ticks clear half ticks
                        0 => {
                            self.other.shown = self.half.on;
                            if self.half.on && self.double.on {
                                (self.double.on, self.double.changed) = (false, now)
                            }
                        }
                        1 => {
                            if self.half.on {
                                (self.half.on, self.half.changed) = (false, now)
                            }
                            self.other.shown = false
                        }
                        _ => {}
                    }
                    self.restart(now);
                }
            }
        }
        // the clock: marks travel (1120 − width) / 120 beats, reaching the centre line after half of that
        let Some((sync, beat_len)) = i.sync.filter(|s| s.1 > 0.0) else {
            return out;
        };
        if self.total == 0.0 {
            self.total = (((1120.0 - crate::width_scaled(vw)) / 120.0) as f64 * beat_len).trunc()
        }
        if self.before == 0.0 {
            self.before =
                (((560.0 - crate::half_width_scaled(vw)) / 120.0) as f64 * beat_len).trunc()
        }
        if self.half_beat == 0.0 {
            self.half_beat = beat_len / 2.0
        }
        let spawn = ((sync + self.before) / self.half_beat) as i64;
        if spawn > self.spawned {
            self.spawned = spawn;
            if self.active(spawn) {
                self.lines.push((now, None));
                self.line_made.get_or_insert(sync);
            }
        }
        let count = (sync / self.half_beat) as i64;
        if count < self.beat {
            self.reset()
        } else if count > self.beat {
            self.beat = count;
            match self.line_made {
                Some(_) if !self.hold_ticks => {
                    if self.active(count) {
                        out.sounds.push("metronomelow");
                        self.flash = now
                    }
                }
                Some(made) if sync > made + self.before / 2.0 => self.hold_ticks = false,
                _ => {}
            }
        }
        // marks past the far end go; faded ones too
        let total = self.total;
        self.lines
            .retain(|l| now - l.0 < total && l.1.is_none_or(|f| now - f < 300.0));
        out
    }

    fn text_img(
        &mut self,
        s: &str,
        size: f32,
        bold: bool,
        h: f32,
        wrap: Option<f32>,
        centre: bool,
    ) -> Option<Arc<Image>> {
        let px = size * h / 768.0 * 4.0 / 3.0;
        let key = (
            s.to_string(),
            (px * 16.0) as u32,
            bold,
            wrap.map_or(0, |w| w as u32) | (centre as u32) << 31,
        );
        if let Some(i) = self.text.get(&key) {
            return i.clone();
        }
        // pText's default face: Aller Light from 20 pt, plain Aller below
        let f = self.fonts[if bold {
            1
        } else if size * h / 768.0 >= 20.0 {
            2
        } else {
            0
        }]
        .as_ref()
        .or(self.fonts[0].as_ref())?;
        let img =
            crate::select::wrapped_text_aligned(f, s, px, wrap.map(|w| w * h / 480.0), centre);
        let img = img.map(Arc::new);
        self.text.insert(key, img.clone());
        img
    }

    fn text_width(&self, s: &str, size: f32, h: usize) -> f32 {
        let px = size * h as f32 / 768.0 * 4.0 / 3.0;
        let f = self.fonts[if size * h as f32 / 768.0 >= 20.0 {
            2
        } else {
            0
        }]
        .as_ref()
        .or(self.fonts[0].as_ref());
        f.map_or(0.0, |f| {
            crate::select::gdi_width(f, s, px) / (h as f32 / 480.0)
        })
    }

    pub fn draw(&mut self, now: f64, (w, h): (usize, usize), sprites: &Sprites) -> Canvas {
        let mut cv = Canvas::new(w, h, 0);
        let (wf, hf, r) = (w as f32, h as f32, h as f32 / 480.0);
        let vw = wf / r;
        // the menu background, 40 % dark, with the mouse parallax (1/180 of the mouse's distance from the centre)
        if let Some(bg) = &self.bg {
            let mouse = self.prev.1;
            let (par, zoom) = if self.parallax {
                (
                    (
                        (mouse.0 * r - wf / 2.0) / 180.0,
                        (mouse.1 * r - hf / 2.0) / 180.0,
                    ),
                    1.01,
                )
            } else {
                ((0.0, 0.0), 1.0)
            };
            let s = (wf / bg.w as f32).max(hf / bg.h as f32) * zoom;
            cv.cmds.push(Cmd::Sprite {
                img: bg.clone(),
                cx: wf / 2.0 - par.0,
                cy: hf / 2.0 - par.1,
                w: bg.w as f32 * s,
                h: bg.h as f32 * s,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0 - self.dark; 3],
                alpha: 1.0,
                additive: false,
            });
        }
        let put = |cv: &mut Canvas,
                   img: &Arc<Image>,
                   x: f32,
                   y: f32,
                   ax: f32,
                   ay: f32,
                   tint: [f32; 3]| {
            let (iw, ih) = (img.w as f32, img.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: (x * r - ax * iw).round() + iw / 2.0,
                cy: (y * r - ay * ih).round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: tint.map(|v| v / 255.0),
                alpha: 1.0,
                additive: false,
            });
        };
        // instructions: 16 pt, centred, 500 wide, from (W/2, 400) down, no shadow
        let instr = (self.l)("OptionsOffsetWizard_Instructions");
        if let Some(img) = self.text_img(&instr, 16.0, false, hf, Some(500.0), true) {
            put(
                &mut cv,
                &img,
                crate::half_width_scaled(vw),
                400.0,
                0.5,
                0.0,
                [255.0; 3],
            )
        }
        // the centre line: VectorScale (0.1, 2), white until the first tick; each tick fades it white → black over 80 ms, and it stays black
        if let Some(t) = self.tick.clone() {
            let k = ((now - self.flash) / 80.0).clamp(0.0, 1.0) as f32;
            let c = if self.flash == f64::MIN {
                255.0
            } else {
                255.0 * (1.0 - k)
            };
            let (tw, th) = (
                t.img.w as f32 / t.scale as f32 * 0.625,
                t.img.h as f32 / t.scale as f32 * 0.625,
            );
            cv.cmds.push(Cmd::Sprite {
                img: t.img.clone(),
                cx: crate::half_width_scaled(vw) * r,
                cy: 240.0 * r,
                w: tw * 0.1 * r,
                h: th * 2.0 * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [c / 255.0; 3],
                alpha: 1.0,
                additive: false,
            });
            // marks: from x 560 to W − 560 over the travel time, fading in 300 ms and out over the last 300, (0.3, 1) wide, popping to full
            // width as they cross the line (back to 0.3 over 100 ms)
            for &(t0, gone) in &self.lines {
                let dt = now - t0;
                let a = (dt / 300.0)
                    .min(1.0)
                    .min((self.total - dt) / 300.0)
                    .clamp(0.0, 1.0) as f32
                    * gone.map_or(1.0, |g| (1.0 - (now - g) / 300.0).max(0.0) as f32);
                let x = 560.0
                    + (crate::width_scaled(vw) - 1120.0) * (dt / self.total).clamp(0.0, 1.0) as f32;
                let half = self.total / 2.0;
                let sx = if dt < half {
                    0.3
                } else {
                    1.0 - 0.7 * ((dt - half) / 100.0).clamp(0.0, 1.0) as f32
                };
                cv.cmds.push(Cmd::Sprite {
                    img: t.img.clone(),
                    cx: x * r,
                    cy: 240.0 * r,
                    w: tw * sx * r,
                    h: th * r,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: a,
                    additive: false,
                });
            }
        }
        // "Universal offset:" 30 pt at (50, 20), the value 30 pt bold YellowGreen after it, flashing white (200 ms) on a change
        let label = (self.l)("OptionsOffsetWizard_UniversalOffset");
        let lw = self.text_width(&label, 30.0, h);
        if let Some(img) = self.text_img(&label, 30.0, false, hf, None, false) {
            put(
                &mut cv,
                &Arc::new(crate::dialog::shadowed(&img, 30.0 * hf / 768.0)),
                50.0,
                20.0,
                0.0,
                0.0,
                [255.0; 3],
            )
        }
        let k = ((now - self.offset_flash) / 200.0).clamp(0.0, 1.0) as f32;
        let col = [0, 1, 2].map(|i| 255.0 + (YELLOW_GREEN[i] - 255.0) * k);
        let value = self.offset_text.clone();
        if let Some(img) = self.text_img(&value, 30.0, true, hf, None, false) {
            put(
                &mut cv,
                &Arc::new(crate::dialog::shadowed(&img, 30.0 * hf / 768.0)),
                50.0 + lw,
                20.0,
                0.0,
                0.0,
                col,
            )
        }
        // checkboxes
        for c in [&self.half, &self.double, &self.other] {
            if !c.shown {
                continue;
            }
            let pop = ((now - c.changed) / 350.0).clamp(0.0, 1.0) as f32;
            let s = if c.on {
                1.2 - 0.2 * ease_out(pop)
            } else {
                0.8 + 0.2 * ease_out(pop)
            };
            if let Some(b) = if c.on { &self.box_on } else { &self.box_off } {
                sprite(
                    &mut cv,
                    b,
                    (c.pos.0 + 8.0) * r,
                    (c.pos.1 + 8.0) * r,
                    r,
                    0.625 * s,
                    0.0,
                    (PINK[0], PINK[1], PINK[2]),
                    1.0,
                    false,
                )
            }
        }
        let labels: Vec<(String, (f32, f32))> = [&self.half, &self.double, &self.other]
            .iter()
            .filter(|c| c.shown)
            .map(|c| (c.label.clone(), c.pos))
            .collect();
        for (label, pos) in labels {
            if let Some(img) = self.text_img(&label, 15.0, false, hf, None, false) {
                put(
                    &mut cv,
                    &Arc::new(crate::dialog::shadowed(&img, 15.0 * hf / 768.0)),
                    pos.0 + 20.0,
                    pos.1 + 8.0,
                    0.0,
                    0.5,
                    [255.0; 3],
                )
            }
        }
        self.back.draw(&mut cv, now, 1.0);
        crate::skinned::draw_cursor_inputs(
            &mut cv,
            sprites,
            &self.inputs,
            now as i32,
            r,
            |x, y| (x, y),
        );
        cv
    }
}
