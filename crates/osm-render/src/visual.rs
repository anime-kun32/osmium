//! The "Visual Settings" drawer at the bottom of the play screen (owned by the Player, see NOTES
//! "Visual Settings drawer"). Virtual units (480 high, vw = W / ratio), sprites built at base y = 480 and moved up by 150 (open), 45 (peeking:
//! only the "Visual Settings" title shows) or 0 (hidden):
//! line (0,78,155) 3 high at the base, (0,0,0,180) 150 high below it; "Visual" 24 bold LightBlue at (0, +3), "Settings" 22 bold white at
//! (50, +18); "Background dim:" / "Toggles" 10 at (20, +48) / (260, +48); dim slider (0..100, 200 wide) at (20, +68); checkboxes (scale 0.8)
//! Disable storyboard (260, +68), Disable video (520, +68), Ignore beatmap skin (260, +88), Ignore beatmap hitsounds (260, +108).
//! The Player opens it at load (stays at least 500 ms; a retry from the play jumps open, else 400 ms ease out) and
//! does not start the song while it is open, nor before the previous track faded out (held at 0.4 until the loader's 1000 ms minimum, so ~1333 ms): the title peeks until then. Each update: hovered = mouse y in (480 − (open ? 150 : 45), 500), x on screen,
//! and the mouse moved > 30 since the drawer was made; hide = (playing: started and not paused) or (replay: not hovered); hovered and not
//! hidden (and not on the skip button) keeps it open, else it closes once the open time ran out: to 45 (peek) or 0 (hidden),
//! 400 ms ease in when that moves it up, 600 ms OutBounce when down. While open the pause menu fades (alpha
//! 1 − (offset − 75) / 75) and takes no input.
//! stable's dim slider takes no arrow keys (its key flag stays off, see NOTES).
//! The hover test also needs the chat hidden, and the drawer opens only while the window has the focus. A dim change glides the nub
//! there over 100 ms (ease out) while the drawer shows, the bar's halves following the nub.
use crate::dialog::{out_bounce, shadowed};
use crate::draw::{Canvas, Cmd};
use crate::select::wrapped_text;
use crate::skinned::{ease_out, Sp};
use osm_assets::{Image, Resources, SkinLookup};
use std::{collections::HashMap, sync::Arc};

const PINK: [u8; 3] = [236, 117, 140];
const GRAY: [u8; 3] = [128, 128, 128];
const WHITE: [u8; 3] = [255, 255, 255];
const OPEN: f32 = 150.0;
const PEEK: f32 = 45.0;
/// checkbox positions from the base: storyboard, video, skin, hitsounds
const CHECKS: [(f32, f32); 4] = [(260.0, 68.0), (520.0, 68.0), (260.0, 88.0), (260.0, 108.0)];
const SLIDER: (f32, f32, f32) = (20.0, 68.0, 200.0);

/// Per-beatmap visual settings (stable keeps them on the beatmap entry, shared by the set's difficulties).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub dim: f64,
    pub storyboard_off: bool,
    pub video_off: bool,
    pub skin_off: bool,
    pub hitsounds_off: bool,
}

impl Settings {
    /// A map without its own settings uses the globals.
    pub fn from_cfg(cfg: &crate::options::Cfg) -> Self {
        Self {
            dim: cfg.num("DimLevel", 80.0).clamp(0.0, 100.0),
            storyboard_off: !cfg.bool("ShowStoryboard", true),
            video_off: !cfg.bool("Video", true),
            skin_off: cfg.bool("IgnoreBeatmapSkins", false),
            hitsounds_off: cfg.bool("IgnoreBeatmapSamples", false),
        }
    }
    /// A map with its own settings (osu!.db's flags: ignore hitsounds, ignore skin, no storyboard, no video): those, the video only
    /// with the Video option on, and the map's dim (`dim`, else the option's).
    pub fn from_map(cfg: &crate::options::Cfg, flags: [bool; 4], dim: Option<i32>) -> Self {
        let [hitsounds_off, skin_off, storyboard_off, video] = flags;
        Self {
            dim: dim
                .map_or(cfg.num("DimLevel", 80.0), f64::from)
                .clamp(0.0, 100.0),
            storyboard_off,
            video_off: !cfg.bool("Video", true) || video,
            skin_off,
            hitsounds_off,
        }
    }
    fn flag(&mut self, i: usize) -> &mut bool {
        match i {
            0 => &mut self.storyboard_off,
            1 => &mut self.video_off,
            2 => &mut self.skin_off,
            _ => &mut self.hitsounds_off,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Dim,
    Storyboard,
    Video,
    Skin,
    Hitsounds,
}

/// One frame's input. `mouse` in window px; `started`: the song runs; `replay`: a replay / Auto (stable's replay mode).
pub struct In {
    pub mouse: (f32, f32),
    pub left: bool,
    pub size: (usize, usize),
    pub started: bool,
    pub paused: bool,
    pub replay: bool,
    pub skip_hovered: bool,
    /// the chat is shown
    pub chat: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Check(usize),
    Slider,
}

pub struct Visual {
    pub s: Settings,
    /// the slider nub's glide: from, to (dim), start
    nub: (f64, f64, f64),
    /// checkboxes that take clicks (greyed out otherwise)
    enabled: [bool; 4],
    open: bool,
    hidden: bool,
    /// No closing before this (0: never opened)
    close_at: f64,
    /// the mouse moved > 30 units since the drawer was made, from where
    moved: bool,
    mouse0: (f32, f32),
    /// offset above the base: (from, to, start, ms, easing 1 out / 2 in / 33 OutBounce)
    off: (f32, f32, f64, f64, u8),
    /// checkbox toggle times (scale pop)
    pop: [f64; 4],
    press: Option<(Target, (f32, f32))>,
    sliding: bool,
    slider_hover: bool,
    prev_left: bool,
    /// checkbox label widths as last drawn (virtual)
    label_w: [f32; 4],
    /// Background dim:, Toggles, the 4 checkbox labels, the dim tooltip
    labels: [String; 7],
    circle: Option<(Sp, Sp)>,
    fonts: [Option<fontdue::Font>; 3],
    text: HashMap<(String, u32, bool), Arc<Image>>,
}

fn ease(e: u8, p: f32) -> f32 {
    match e {
        1 => ease_out(p),
        2 => p * p,
        _ => out_bounce(p),
    }
}

impl Visual {
    /// `strings`: the OsuString table; `has_sb` / `has_video`: the map has a storyboard / video (greys those boxes out
    /// unless already checked; video also needs cfg Video); `mouse`: window px now.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        skin: &SkinLookup,
        res: &[&Resources],
        strings: &HashMap<String, String>,
        s: Settings,
        has_sb: bool,
        has_video: bool,
        video_cfg: bool,
        replay: bool,
        mouse: (f32, f32),
        h: usize,
        now: f64,
    ) -> Self {
        let l = |k: &str| strings.get(k).cloned().unwrap_or_else(|| k.to_string());
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let r = h.max(1) as f32 / 480.0;
        // the boxes checked at load pop like a toggle (from the unchecked ctor state)
        let flags = [s.storyboard_off, s.video_off, s.skin_off, s.hitsounds_off];
        Self {
            nub: (s.dim, s.dim, f64::MIN),
            s,
            enabled: [
                s.storyboard_off || has_sb,
                video_cfg && (s.video_off || has_video),
                true,
                true,
            ],
            open: false,
            hidden: replay,
            close_at: 0.0,
            moved: false,
            mouse0: (mouse.0 / r, mouse.1 / r),
            off: (0.0, 0.0, now, 0.0, 1),
            pop: flags.map(|f| if f { now } else { f64::MIN }),
            press: None,
            sliding: false,
            slider_hover: false,
            prev_left: false,
            label_w: [0.0; 4],
            labels: [
                "FunSpoiler_BackgroundDim",
                "FunSpoiler_Toggles",
                "FunSpoiler_Storyboard",
                "FunSpoiler_Video",
                "FunSpoiler_Skin",
                "FunSpoiler_Hitsounds",
                "FunSpoiler_Dim_Tooltip",
            ]
            .map(l),
            circle: get("circle-full").zip(get("circle-empty")),
            fonts: [font("Aller"), font("Aller_Lt"), font("Aller_Bd")],
            text: HashMap::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }
    /// retracted all the way
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    fn off_at(&self, now: f64) -> f32 {
        let (a, b, t0, ms, e) = self.off;
        if ms <= 0.0 {
            return b;
        }
        a + (b - a) * ease(e, ((now - t0) / ms).clamp(0.0, 1.0) as f32)
    }
    fn tween(&mut self, to: f32, ms: f64, e: u8, now: f64) {
        self.off = (self.off_at(now), to, now, ms, e)
    }

    /// Open (at load `long` = at least 500 ms; `instant` = no slide).
    pub fn show(&mut self, long: bool, instant: bool, now: f64) {
        self.close_at = now + if long { 500.0 } else { 0.0 };
        if !self.open {
            if instant {
                self.off = (OPEN, OPEN, now, 0.0, 1)
            } else {
                self.tween(OPEN, 400.0, 1, now)
            }
            self.open = true;
        }
    }

    fn close(&mut self, hide: bool, now: f64) {
        if now < self.close_at || (hide == self.hidden && !self.open) {
            return;
        }
        self.hidden = hide;
        let to = if hide { 0.0 } else { PEEK };
        // moving up (or staying): 400 ms ease in; down: 600 ms OutBounce
        if self.off_at(now) <= to {
            self.tween(to, 400.0, 2, now)
        } else {
            self.tween(to, 600.0, 33, now)
        }
        (self.press, self.sliding) = (None, false);
        self.open = false;
    }

    /// The nub's dim value at `now`.
    fn nub_at(&self, now: f64) -> f64 {
        let (a, b, t) = self.nub;
        a + (b - a) * ease_out(((now - t) / 100.0) as f32) as f64
    }

    fn set_dim(
        &mut self,
        v: f64,
        sound: bool,
        now: f64,
        out: &mut (Vec<(&'static str, f32)>, Vec<Change>),
    ) {
        let v = v.clamp(0.0, 100.0);
        if v == self.s.dim {
            return;
        }
        // (it glides while drawn, else jumps)
        self.nub = if self.off_at(now) > 0.0 {
            (self.nub_at(now), v, now)
        } else {
            (v, v, f64::MIN)
        };
        self.s.dim = v;
        out.1.push(Change::Dim);
        if sound {
            out.0.push(("sliderbar", 1.0 + v as f32 / 100.0 * 0.2))
        }
    }

    fn check_hit(&self, i: usize, m: (f32, f32), base: f32) -> bool {
        let (x, y) = (CHECKS[i].0, base + CHECKS[i].1);
        // the circle (16 units at 0.8) and the label
        self.enabled[i]
            && m.0 >= x
            && m.0 < x + 16.0 + self.label_w[i]
            && m.1 >= y
            && m.1 < y + 16.0
    }

    /// Bar ± 7 of its heights above and below, or the nub.
    fn slider_hit(&self, m: (f32, f32), base: f32) -> bool {
        let (x, y, w) = (SLIDER.0, base + SLIDER.1, SLIDER.2);
        m.0 >= x - 6.0 && m.0 <= x + w + 6.0 && m.1 >= y - 7.0 && m.1 <= y + 8.0
    }

    /// One frame: sounds (name, pitch) and what changed.
    pub fn update(&mut self, now: f64, i: &In) -> (Vec<(&'static str, f32)>, Vec<Change>) {
        let mut out = (vec![], vec![]);
        let r = i.size.1.max(1) as f32 / 480.0;
        let (vw, m) = (i.size.0 as f32 / r, (i.mouse.0 / r, i.mouse.1 / r));
        if !self.moved && (m.0 - self.mouse0.0).hypot(m.1 - self.mouse0.1) > 30.0 {
            self.moved = true
        }
        let hover = !i.chat
            && m.1 > 480.0 - if self.open { OPEN } else { PEEK }
            && m.1 < 500.0
            && m.0 >= 0.0
            && m.0 < vw
            && self.moved;
        let hide = if i.replay {
            !hover
        } else {
            i.started && !i.paused
        };
        if !hide && hover && !i.skip_hovered && crate::window_active() {
            self.show(false, false, now)
        } else {
            self.close(hide, now)
        }
        // the controls (in the drawer's sprite manager, at their current positions); clicks on release within 10 units
        let base = 480.0 - self.off_at(now);
        let visible = self.off_at(now) > 0.0;
        let (press, release) = (i.left && !self.prev_left, !i.left && self.prev_left);
        self.prev_left = i.left;
        self.slider_hover = visible && self.slider_hit(m, base);
        if press && visible {
            if self.slider_hover {
                self.press = Some((Target::Slider, m))
            } else if let Some(k) = (0..4).find(|&k| self.check_hit(k, m, base)) {
                self.press = Some((Target::Check(k), m))
            }
        }
        let value = |m: (f32, f32)| ((m.0 - SLIDER.0) / SLIDER.2).clamp(0.0, 1.0) as f64 * 100.0;
        match self.press {
            // slider: 5 vertically first never slides; > 2.5 sideways while < 5 vertically slides
            Some((Target::Slider, p0)) => {
                let (dx, dy) = (m.0 - p0.0, m.1 - p0.1);
                if !self.sliding && dy.abs() >= 5.0 {
                    self.press = None
                } else {
                    self.sliding |= dx.abs() > 2.5;
                    if self.sliding {
                        self.set_dim(value(m), true, now, &mut out)
                    }
                    if release {
                        self.set_dim(value(m), false, now, &mut out);
                        (self.press, self.sliding) = (None, false)
                    }
                }
            }
            Some((Target::Check(k), p0)) if release => {
                if (m.0 - p0.0).hypot(m.1 - p0.1) < 10.0 && self.check_hit(k, m, base) {
                    let f = self.s.flag(k);
                    *f = !*f;
                    out.0
                        .push((if *f { "!check-on" } else { "!check-off" }, 1.0));
                    out.1.push(
                        [
                            Change::Storyboard,
                            Change::Video,
                            Change::Skin,
                            Change::Hitsounds,
                        ][k],
                    );
                    self.pop[k] = now;
                }
                self.press = None;
            }
            _ => {}
        }
        out
    }

    /// The pause menu's alpha under the drawer.
    pub fn pause_alpha(&self, now: f64) -> f32 {
        1.0 - ((self.off_at(now) - PEEK - 30.0) / (OPEN - PEEK - 30.0)).clamp(0.0, 1.0)
    }

    /// The slider's tooltip ("{0}% dimmed") while it is hovered.
    pub fn tooltip(&self) -> Option<String> {
        self.slider_hover.then(|| {
            self.labels[6]
                .replace("{0}", &(self.s.dim as i32).to_string())
                .replace("{1}", "100")
        })
    }

    /// Rendered text (size in stable units, shadowed like every non-black pSpriteText); Aller Light from 20 pt.
    fn text(&mut self, s: &str, size: f32, bold: bool, h: f32) -> Option<Arc<Image>> {
        let pt = size * h / 768.0;
        let key = (s.to_string(), (pt * 16.0) as u32, bold);
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let font = self.fonts[if bold {
            2
        } else if pt >= 20.0 {
            1
        } else {
            0
        }]
        .as_ref()?;
        let img = Arc::new(shadowed(&wrapped_text(font, s, pt * 4.0 / 3.0, None)?, pt));
        self.text.insert(key, img.clone());
        Some(img)
    }

    /// Inserted before the cursor (`cv.cursor`), on top of everything else of the play screen.
    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        let off = self.off_at(now);
        if !self.open && self.hidden && off <= 0.0 {
            return;
        }
        let (h, at, n0) = (
            cv.h as f32,
            cv.cursor.unwrap_or(cv.cmds.len()),
            cv.cmds.len(),
        );
        let r = h / 480.0;
        let vw = cv.w as f32 / r;
        let base = 480.0 - off;
        let rect = |cv: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, c: [u8; 3], a: f32| {
            cv.rect(x0 * r, y0 * r, x1 * r, y1 * r, c.map(f32::from), a, false)
        };
        let ws = crate::width_scaled(vw);
        rect(cv, 0.0, base, ws, base + 3.0, [0, 78, 155], 1.0);
        rect(cv, 0.0, base + 3.0, ws, base + 153.0, [0; 3], 180.0 / 255.0);
        let put = |cv: &mut Canvas, img: Arc<Image>, x: f32, y: f32, c: [u8; 3]| {
            let (iw, ih) = (img.w as f32, img.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img,
                cx: (x * r).round() + iw / 2.0,
                cy: (y * r).round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: c.map(|v| v as f32 / 255.0),
                alpha: 1.0,
                additive: false,
            });
        };
        // slider: pink bar left of the nub, α0.5 right of it, `circle-empty` nub centred on the bar's top
        let (sx, sy, sw) = (SLIDER.0, base + SLIDER.1, SLIDER.2);
        let nx = sx + sw * (self.nub_at(now) / 100.0) as f32;
        let nw = self
            .circle
            .as_ref()
            .map_or(10.0, |c| c.1.img.w as f32 * 0.625 / c.1.scale as f32);
        rect(cv, sx, sy, (nx - nw / 2.0).max(sx), sy + 0.94, PINK, 1.0);
        let right = (nx + nw / 2.0).min(sx + sw);
        if right < sx + sw {
            cv.rect(
                right * r,
                sy * r,
                (sx + sw) * r,
                (sy + 0.94) * r,
                PINK.map(f32::from),
                0.5,
                false,
            )
        }
        let tex = |cv: &mut Canvas, sp: &Sp, x: f32, y: f32, scale: f32, c: [u8; 3]| {
            let k = 0.625 * scale / sp.scale as f32 * r;
            cv.cmds.push(Cmd::Sprite {
                img: sp.img.clone(),
                cx: x * r,
                cy: y * r,
                w: sp.img.w as f32 * k,
                h: sp.img.h as f32 * k,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: c.map(|v| v as f32 / 255.0),
                alpha: 1.0,
                additive: false,
            });
        };
        if let Some((_, empty)) = &self.circle {
            tex(cv, empty, nx, sy, 1.0, PINK)
        }
        // checkboxes: circle at +(8,8) scale 0.8, pops ×1.2 (on) / ×0.8 (off) → 0.8 over 350 ms; label 12 CentreLeft at +(16,8); greyed out when disabled
        let flags = [
            self.s.storyboard_off,
            self.s.video_off,
            self.s.skin_off,
            self.s.hitsounds_off,
        ];
        for k in 0..4 {
            let (x, y) = (CHECKS[k].0, base + CHECKS[k].1);
            let c = if self.enabled[k] { PINK } else { GRAY };
            let e = ease_out(((now - self.pop[k]) / 350.0) as f32);
            let pop = if self.pop[k] == f64::MIN {
                1.0
            } else if flags[k] {
                1.2 - 0.2 * e
            } else {
                0.8 + 0.2 * e
            };
            if let Some((full, empty)) = &self.circle {
                tex(
                    cv,
                    if flags[k] { full } else { empty },
                    x + 8.0,
                    y + 8.0,
                    0.8 * pop,
                    c,
                )
            }
            let label = self.labels[2 + k].clone();
            if let Some(img) = self.text(&label, 12.0, false, h) {
                let ih = img.h as f32 / r;
                self.label_w[k] = img.w as f32 / r;
                put(
                    cv,
                    img,
                    x + 16.0,
                    y + 8.0 - ih / 2.0,
                    if self.enabled[k] { WHITE } else { GRAY },
                )
            }
        }
        let (dim_l, tog_l) = (self.labels[0].clone(), self.labels[1].clone());
        for (s, size, bold, x, y, c) in [
            ("Visual", 24.0, true, 0.0, 3.0, [173, 216, 230]),
            ("Settings", 22.0, true, 50.0, 18.0, WHITE),
            (dim_l.as_str(), 10.0, false, 20.0, 48.0, WHITE),
            (tog_l.as_str(), 10.0, false, 260.0, 48.0, WHITE),
        ] {
            if let Some(img) = self.text(s, size, bold, h) {
                put(cv, img, x, base + y, c)
            }
        }
        let n = cv.cmds.len() - n0;
        cv.cmds[at..].rotate_right(n);
        if let Some(c) = cv.cursor.as_mut() {
            *c += n
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_maps_own_settings_replace_the_options() {
        let mut cfg = crate::options::Cfg::default();
        cfg.set("IgnoreBeatmapSamples", "1".to_string());
        assert!(Settings::from_cfg(&cfg).hitsounds_off);
        // the map's flags win, its dim too; the video stays off while the Video option is
        let s = Settings::from_map(&cfg, [false, true, false, false], Some(40));
        assert_eq!(
            (s.hitsounds_off, s.skin_off, s.video_off, s.dim),
            (false, true, false, 40.0)
        );
        cfg.set("Video", "0".to_string());
        assert!(Settings::from_map(&cfg, [false; 4], None).video_off);
    }

    use super::*;

    fn bare(replay: bool) -> Visual {
        let s = Settings {
            dim: 80.0,
            storyboard_off: false,
            video_off: false,
            skin_off: false,
            hitsounds_off: false,
        };
        Visual {
            nub: (s.dim, s.dim, f64::MIN),
            s,
            enabled: [false, false, true, true],
            open: false,
            hidden: replay,
            close_at: 0.0,
            moved: false,
            mouse0: (320.0, 240.0),
            off: (0.0, 0.0, 0.0, 0.0, 1),
            pop: [f64::MIN; 4],
            press: None,
            sliding: false,
            slider_hover: false,
            prev_left: false,
            label_w: [0.0; 4],
            labels: Default::default(),
            circle: None,
            fonts: [None, None, None],
            text: HashMap::new(),
        }
    }
    fn at(m: (f32, f32), left: bool, started: bool, paused: bool) -> In {
        In {
            mouse: m,
            left,
            size: (640, 480),
            started,
            paused,
            replay: false,
            skip_hovered: false,
            chat: false,
        }
    }

    #[test]
    fn opens_at_load_holds_while_hovered_and_hides_once_playing() {
        let mut v = bare(false);
        v.show(true, false, 0.0);
        v.update(100.0, &at((320.0, 240.0), false, false, false));
        assert!(v.is_open(), "held open for 500 ms");
        // the mouse has to move 30 first; then hovering the open drawer keeps it open
        v.update(600.0, &at((320.0, 400.0), false, false, false));
        assert!(v.is_open());
        v.update(700.0, &at((320.0, 100.0), false, false, false));
        assert!(!v.is_open(), "closes once left");
        assert_eq!(v.off_at(700.0 + 600.0), PEEK, "peeks while not started");
        v.update(1400.0, &at((320.0, 100.0), false, true, false));
        assert_eq!(v.off_at(1400.0 + 600.0), 0.0, "hidden while playing");
        v.update(2100.0, &at((320.0, 470.0), false, true, false));
        assert!(!v.is_open(), "no opening while playing");
        v.update(2200.0, &at((320.0, 470.0), false, true, true));
        assert!(v.is_open(), "paused: hovering the bottom opens it");
        assert_eq!(v.pause_alpha(2200.0 + 400.0), 0.0);
    }

    #[test]
    fn slider_drags_and_checkboxes_toggle_on_release() {
        let mut v = bare(false);
        v.show(false, true, 0.0);
        v.moved = true;
        let y = 480.0 - OPEN + SLIDER.1;
        v.update(10.0, &at((70.0, y), true, false, false));
        let (_, ch) = v.update(20.0, &at((120.0, y + 1.0), true, false, false));
        v.update(30.0, &at((120.0, y + 1.0), false, false, false));
        assert!((v.s.dim - 50.0).abs() < 1e-6 && ch.contains(&Change::Dim));
        let cy = 480.0 - OPEN + CHECKS[3].1 + 8.0;
        v.update(40.0, &at((CHECKS[3].0 + 8.0, cy), true, false, false));
        let (snd, ch) = v.update(50.0, &at((CHECKS[3].0 + 8.0, cy), false, false, false));
        assert!(v.s.hitsounds_off && ch == vec![Change::Hitsounds] && snd[0].0 == "!check-on");
        // disabled (no storyboard) boxes ignore clicks
        let cy = 480.0 - OPEN + CHECKS[0].1 + 8.0;
        v.update(60.0, &at((CHECKS[0].0 + 8.0, cy), true, false, false));
        v.update(70.0, &at((CHECKS[0].0 + 8.0, cy), false, false, false));
        assert!(!v.s.storyboard_off);
    }
}
