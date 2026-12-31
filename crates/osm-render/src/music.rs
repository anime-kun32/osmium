//! Main-menu music controls: seven FontAwesome 14 buttons (field 8 = top right, Centre) at x = 136, 116 … 16 from the
//! right, y 11 (prev, play, pause, stop, next, info, "jump to"), the seek bar (two white-pixel sprites 134×3 at (143, 20), TopLeft:
//! back (20,20,20,128) → (60,60,60,128) on hover over 100 ms, front (255,255,255,128) 134·song/length wide) and the now-playing banner.
//! Buttons: hover = Scale → 1.2 over 100 ms (easing 1) from the current scale, leave = back to 1 the same way, "click-short" on hover;
//! click (on press) = Scale 1.1 → 1.2 over 100 ms, the handler plays "click-short-confirm".
use crate::draw::{Canvas, Cmd};
use crate::skinned::{ease_out, Sp};
use osm_assets::Image;
use std::{cell::RefCell, sync::Arc};

/// What the caller has to do (stable's handlers; the menu shows the centre notice).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Music {
    None,
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    /// R: a random track (no notice)
    Random,
    /// seek to this fraction of the track
    Seek(f32),
    /// "View song info": `permanent` is the new PermanentSongInfo
    Info {
        permanent: bool,
    },
    /// "Jump To window" (the list button, J, F6): opens / closes the Jump To window; the caller plays the click when it opens
    Jump,
}

const GLYPHS: [char; 7] = [
    '\u{f048}', '\u{f04b}', '\u{f04c}', '\u{f04d}', '\u{f051}', '\u{f129}', '\u{f0c9}',
];
const TIPS: [&str; 7] = [
    "Previous track",
    "Play",
    "Pause",
    "Stop the music!",
    "Next track",
    "View song info",
    "Jump To window",
];
const BAR_TIP: &str = "Click to seek to a specific point in the song.";

/// The now-playing banner: "Artist - Title" (14, cut to 350 wide with "...") and `menu-np` (origin (100, 0)),
/// sliding from x − 80 to x + 10 from the right edge (1000 ms, easing 1) while fading in (linear); without PermanentSongInfo both go
/// back out over [6000, 8000]. The buttons and seek bar ("b" sprites) move 20 down over 400 ms and back over [7600, 8000].
struct Np {
    text: String,
    at: f64,
    /// buttons' offset when it started
    off0: f32,
}

pub struct MusicControls {
    awesome: Option<fontdue::Font>,
    text_fonts: [Option<fontdue::Font>; 2],
    pub(crate) np_sprite: Option<Sp>,
    /// per button: (hovered, since, scale when the change happened), last click
    hover: [(bool, f64, f32); 7],
    click: [f64; 7],
    bar_hover: (bool, f64, f32),
    pub permanent: bool,
    np: Option<Np>,
    /// glyph and banner images for a window height
    cache: RefCell<Option<(usize, Vec<Arc<Image>>, Option<(String, Arc<Image>)>)>>,
}

impl MusicControls {
    pub(crate) fn new(
        awesome: Option<fontdue::Font>,
        text_fonts: [Option<fontdue::Font>; 2],
        np_sprite: Option<Sp>,
    ) -> Self {
        Self {
            awesome,
            text_fonts,
            np_sprite,
            hover: [(false, f64::MIN, 1.0); 7],
            click: [f64::MIN; 7],
            bar_hover: (false, f64::MIN, 0.0),
            permanent: false,
            np: None,
            cache: RefCell::new(None),
        }
    }

    fn glyphs(
        &self,
        h: usize,
    ) -> std::cell::Ref<'_, Option<(usize, Vec<Arc<Image>>, Option<(String, Arc<Image>)>)>> {
        if self.cache.borrow().as_ref().is_none_or(|c| c.0 != h) {
            let px = 14.0 * h as f32 / 576.0;
            let g = self.awesome.as_ref().map_or(vec![], |f| {
                GLYPHS
                    .iter()
                    .filter_map(|c| crate::select::text_image(f, &c.to_string(), px).map(Arc::new))
                    .collect()
            });
            *self.cache.borrow_mut() = Some((h, g, None));
        }
        self.cache.borrow()
    }

    /// Start the banner for `text` at `now`.
    pub fn now_playing(&mut self, text: String, now: f64) {
        let off0 = self.offset(now);
        self.np = Some(Np {
            text,
            at: now,
            off0,
        });
        if let Some(c) = self.cache.borrow_mut().as_mut() {
            c.2 = None
        }
    }

    /// vertical offset of the buttons and bar (virtual units)
    fn offset(&self, now: f64) -> f32 {
        let Some(np) = &self.np else { return 0.0 };
        let t = now - np.at;
        if t < 0.0 {
            return np.off0;
        }
        if t < 400.0 {
            return np.off0 + (20.0 - np.off0) * (t / 400.0) as f32;
        }
        if self.permanent || t < 7600.0 {
            20.0
        } else {
            20.0 * (1.0 - ((t - 7600.0) / 400.0).clamp(0.0, 1.0) as f32)
        }
    }

    fn scale(&self, i: usize, now: f64) -> f32 {
        let (on, since, from) = self.hover[i];
        if on && now - self.click[i] < 100.0 && self.click[i] >= since {
            return 1.1 + 0.1 * ease_out(((now - self.click[i]) / 100.0) as f32);
        }
        let to = if on { 1.2 } else { 1.0 };
        from + (to - from) * ease_out(((now - since) / 100.0) as f32)
    }

    /// bar back colour (grey level)
    fn bar_grey(&self, now: f64) -> f32 {
        let (on, since, from) = self.bar_hover;
        let to = if on { 60.0 } else { 20.0 };
        if since == f64::MIN {
            return to;
        }
        from + (to - from) * ((now - since) / 100.0).clamp(0.0, 1.0) as f32
    }

    /// Mouse in virtual units (`mouse`), `pressed` = left press, `active` = the controls take input, `keys`: z/←, x, c, v/→, r, j and
    /// F1–F6 as '\u{F001}'…'\u{F006}' (the letters and arrows only in the menu). Returns sounds, the action and
    /// whether the mouse is over a control.
    pub fn update(
        &mut self,
        now: f64,
        (vw, h): (f32, usize),
        (mx, my): (f32, f32),
        pressed: bool,
        keys: &[char],
        active: bool,
        sounds: &mut Vec<&'static str>,
    ) -> (Music, bool) {
        let off = self.offset(now);
        let sizes: Vec<(f32, f32)> = self
            .glyphs(h)
            .as_ref()
            .unwrap()
            .1
            .iter()
            .map(|g| (g.w as f32 * 480.0 / h as f32, g.h as f32 * 480.0 / h as f32))
            .collect();
        let mut act = Music::None;
        let mut over = false;
        for i in 0..GLYPHS.len() {
            let (cx, cy) = (vw - (136.0 - 20.0 * i as f32), 11.0 + off);
            let s = self.scale(i, now);
            let (gw, gh) = sizes.get(i).copied().unwrap_or((14.0, 14.0));
            let on = active && (mx - cx).abs() <= gw * s / 2.0 && (my - cy).abs() <= gh * s / 2.0;
            over |= on;
            if on != self.hover[i].0 {
                if on {
                    sounds.push("click-short")
                }
                self.hover[i] = (on, now, s);
            }
            if on && pressed {
                self.click[i] = now;
                act = [
                    Music::Prev,
                    Music::Play,
                    Music::Pause,
                    Music::Stop,
                    Music::Next,
                    Music::Info {
                        permanent: !self.permanent,
                    },
                    Music::Jump,
                ][i];
                if act != Music::Jump {
                    sounds.push("click-short-confirm")
                }
            }
        }
        let bx = vw - 143.0;
        let on_bar = active && mx >= bx && mx < bx + 134.0 && my >= 20.0 + off && my < 23.0 + off;
        over |= on_bar;
        if on_bar != self.bar_hover.0 {
            self.bar_hover = (on_bar, now, self.bar_grey(now))
        }
        if on_bar && pressed {
            act = Music::Seek(((mx - bx) / 134.0).min(1.0))
        }
        if active {
            for &k in keys {
                let a = match k {
                    'z' | '\u{2190}' | '\u{F001}' => Music::Prev,
                    'x' | '\u{F002}' => Music::Play,
                    'c' | '\u{F003}' => Music::Pause,
                    '\u{F004}' => Music::Stop,
                    'v' | '\u{2192}' | '\u{F005}' => Music::Next,
                    'r' => Music::Random,
                    'j' | '\u{F006}' => Music::Jump,
                    _ => continue,
                };
                if a != Music::Random && a != Music::Jump {
                    sounds.push("click-short-confirm")
                }
                act = a;
            }
        }
        if let Music::Info { permanent } = act {
            self.permanent = permanent
        }
        (act, over)
    }

    /// tooltip of the hovered control
    pub fn tooltip(&self) -> Option<&'static str> {
        (0..GLYPHS.len())
            .find(|&i| self.hover[i].0)
            .map(|i| TIPS[i])
            .or(self.bar_hover.0.then_some(BAR_TIP))
    }

    /// `progress` = song position / length (None: no length).
    pub fn draw(&self, cv: &mut Canvas, now: f64, ratio: f32, progress: Option<f32>) {
        let (w, h) = (cv.w as f32, cv.h);
        let vw = w / ratio;
        let off = self.offset(now);
        self.draw_np(cv, now, ratio, vw);
        let glyphs = self.glyphs(h).as_ref().unwrap().1.clone();
        for (i, g) in glyphs.iter().enumerate() {
            let s = self.scale(i, now);
            let (gw, gh) = (g.w as f32 * s, g.h as f32 * s);
            cv.cmds.push(Cmd::Sprite {
                img: g.clone(),
                cx: (vw - (136.0 - 20.0 * i as f32)) * ratio,
                cy: (11.0 + off) * ratio,
                w: gw,
                h: gh,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: 1.0,
                additive: false,
            });
        }
        let (bx, by) = ((vw - 143.0) * ratio, (20.0 + off) * ratio);
        let g = self.bar_grey(now);
        // the colour's alpha byte 128 multiplies the alpha (0 < A < 255)
        cv.rect(
            bx,
            by,
            bx + 134.0 * ratio,
            by + 3.0 * ratio,
            [g; 3],
            128.0 / 255.0,
            false,
        );
        if let Some(p) = progress {
            cv.rect(
                bx,
                by,
                bx + 134.0 * ratio * p.max(0.0),
                by + 3.0 * ratio,
                [255.0; 3],
                128.0 / 255.0,
                false,
            )
        }
    }

    fn draw_np(&self, cv: &mut Canvas, now: f64, ratio: f32, vw: f32) {
        let Some(np) = &self.np else { return };
        let t = now - np.at;
        if t < 0.0 {
            return;
        }
        let h = cv.h;
        let img = {
            let mut c = self.cache.borrow_mut();
            let c = c.as_mut().unwrap();
            if c.2.as_ref().is_none_or(|(s, _)| *s != np.text) {
                // pSpriteText 14: pt = 14·H/768, Aller Light from 20 pt; shortened until at most 350 wide, then "..."
                let pt = 14.0 * h as f32 / 768.0;
                let img = self.text_fonts[(pt >= 20.0) as usize]
                    .as_ref()
                    .and_then(|f| {
                        let px = pt * 4.0 / 3.0;
                        let wid = |s: &str| crate::select::gdi_width(f, s, px) / ratio;
                        let mut s = np.text.clone();
                        let cut = wid(&s) > 350.0;
                        while wid(&s) > 350.0 && !s.is_empty() {
                            s.pop();
                        }
                        if cut {
                            s.push_str("...")
                        }
                        crate::select::text_image(f, &s, px)
                    });
                c.2 = img.map(|i| (np.text.clone(), Arc::new(i)));
            }
            c.2.as_ref().map(|x| x.1.clone())
        };
        let Some(img) = img else { return };
        let x = img.w as f32 / ratio;
        // position (from the right edge) and alpha of the shared transforms
        let (mut pos, mut a) = (
            x - 80.0 + 90.0 * ease_out((t / 1000.0) as f32),
            (t / 1000.0).clamp(0.0, 1.0) as f32,
        );
        if !self.permanent && t >= 6000.0 {
            let k = ((t - 6000.0) / 2000.0) as f32;
            pos = x + 10.0 - 90.0 * ease_out(k);
            a = 1.0 - k.clamp(0.0, 1.0);
        }
        if a <= 0.0 {
            return;
        }
        let ax = (vw - pos) * ratio;
        if let Some(sp) = &self.np_sprite {
            let k = 0.625 / sp.scale as f32 * ratio;
            let (sw, sh) = (sp.img.w as f32 * k, sp.img.h as f32 * k);
            // custom origin (100, 0) in 1x texture pixels
            let left = ax - 100.0 * 0.625 * ratio;
            cv.cmds.push(Cmd::Sprite {
                img: sp.img.clone(),
                cx: left + sw / 2.0,
                cy: sh / 2.0,
                w: sw,
                h: sh,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: a,
                additive: false,
            });
        }
        // origin (0, −2): the text sits 2 below the top
        let (iw, ih) = (img.w as f32, img.h as f32);
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: ax.round() + iw / 2.0,
            cy: (2.0 * ratio).round() + ih / 2.0,
            w: iw,
            h: ih,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: a,
            additive: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_pushes_the_buttons_down_and_back() {
        let mut m = MusicControls::new(None, [None, None], None);
        m.now_playing("a - b".into(), 1000.0);
        assert_eq!(m.offset(1000.0), 0.0);
        assert_eq!(m.offset(1200.0), 10.0);
        assert_eq!(m.offset(5000.0), 20.0);
        assert_eq!(m.offset(9100.0), 0.0);
        m.permanent = true;
        assert_eq!(m.offset(9100.0), 20.0);
    }

    #[test]
    fn hover_grows_and_a_click_pops() {
        let mut m = MusicControls::new(None, [None, None], None);
        m.hover[0] = (true, 0.0, 1.0);
        assert!((m.scale(0, 100.0) - 1.2).abs() < 1e-6);
        m.click[0] = 200.0;
        assert!((m.scale(0, 200.0) - 1.1).abs() < 1e-6 && (m.scale(0, 300.0) - 1.2).abs() < 1e-6);
    }
}
