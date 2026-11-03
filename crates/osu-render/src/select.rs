//! Song select: the beatmap carousel. Panel layout (`menu-button-background` CentreLeft, title 16 at (5,-16),
//! "artist // creator" 12 at (6,-4), version 12 at (6,7); colours: set (235,73,153,240), difficulty (0,150,236,240), selected (255,255,255,220)),
//! `songselect-top` / `songselect-bottom`. Units: 640x480 field, ratio = h / 480.
//! shortcut: panel spacing (58), carousel x / curve, text scale and the top info text are fitted to `osu-screenshots/songselection.png`, the scroll easing is a guess;
//! no thumbnails, stars, sorting/groups, search, mods/random buttons, leaderboard. Upgrade when porting the carousel class itself.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{blit, draw_cursor_inputs, Sp, Sprites};
use osu_assets::{Image, Resources, SkinLookup};
use osu_beatmap::judge::Input;
use std::{collections::HashMap, path::{Path, PathBuf}, sync::Arc};

const SPACING: f32 = 58.0;
/// glyph em = size * ratio * this; measured on the reference screenshot (`osu-screenshots/songselection.png`), not ported
const TEXT_SCALE: f32 = 0.85;

pub struct Diff { pub path: PathBuf, pub title: String, pub artist: String, pub creator: String, pub version: String }

/// Every .osu in each set folder of `songs`, sets sorted by folder name, difficulties by object count (a rough stand-in for star rating).
pub fn scan(songs: &Path) -> Vec<Vec<Diff>> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(songs).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    dirs.iter().filter_map(|d| {
        let mut v: Vec<(usize, Diff)> = std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "osu")).filter_map(|path| {
            let bm = osu_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(&path).ok()?));
            let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
            Some((bm.hit_objects.len(), Diff { title: m("Title"), artist: m("Artist"), creator: m("Creator"), version: m("Version"), path }))
        }).collect();
        v.sort_by_key(|d| d.0);
        (!v.is_empty()).then(|| v.into_iter().map(|d| d.1).collect())
    }).collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action { None, Play, Back, /// the selected set changed: start its preview
    Preview }

pub struct SongSelect {
    pub sets: Vec<Vec<Diff>>,
    /// (set, difficulty)
    pub sel: (usize, usize),
    panel: Sp, top: Option<Sp>, bottom: Option<Sp>, bg: Arc<Image>,
    /// Aller, Aller_Bd
    fonts: [Option<fontdue::Font>; 2],
    text: HashMap<(String, u32, bool), Arc<Image>>,
    scroll: f32,
    prev_down: bool,
    prev_t: f64,
    inputs: Vec<Input>,
}

impl SongSelect {
    pub fn new(sets: Vec<Vec<Diff>>, skin: &SkinLookup, res: &[&Resources], start: usize) -> Option<Self> {
        let get = |n: &str| skin.find(n).map(|f| Sp { img: Arc::new(f.img), scale: f.scale });
        let fonts = ["Aller", "Aller_Bd"].map(|n| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()));
        let bg = Arc::new(res.iter().find_map(|r| r.image_any("menu-background"))?);
        let sel = (start.min(sets.len().saturating_sub(1)), 0);
        let mut s = Self { sets, sel, panel: get("menu-button-background")?, top: get("songselect-top"), bottom: get("songselect-bottom"), bg, fonts, text: HashMap::new(), scroll: 0.0, prev_down: false, prev_t: 0.0, inputs: vec![] };
        s.scroll = s.row_of(sel) as f32;
        Some(s)
    }

    pub fn selected(&self) -> Option<&Diff> { self.sets.get(self.sel.0)?.get(self.sel.1) }

    /// Rows top to bottom: a collapsed set is one row, the selected set one row per difficulty.
    fn rows(&self) -> Vec<(usize, usize)> {
        self.sets.iter().enumerate().flat_map(|(i, s)| if i == self.sel.0 { (0..s.len()).map(|d| (i, d)).collect() } else { vec![(i, 0)] }).collect()
    }

    fn row_of(&self, sel: (usize, usize)) -> usize { self.rows().iter().position(|&r| r == sel).unwrap_or(0) }

    /// `keys`: ↑ ↓ (difficulty, crossing sets), ← → (set), `\n` play, `\x1b` back. Returns the sounds to play and the requested action.
    /// `buttons`: raw held mouse buttons (the cursor expands on any); `taken`: an overlay took the mouse, so no clicks here.
    pub fn update(&mut self, now: f64, mouse: (f32, f32), buttons: i32, keys: &[char], (w, h): (usize, usize), taken: bool) -> (Vec<&'static str>, Action) {
        let raw = buttons;
        let buttons = if taken { 0 } else { buttons };
        let ratio = h as f32 / 480.0;
        let dt = (now - self.prev_t).clamp(0.0, 100.0);
        self.prev_t = now;
        let (mut sounds, mut action) = (vec![], Action::None);
        if self.sets.is_empty() { return (sounds, if keys.contains(&'\x1b') { Action::Back } else { Action::None }) }
        let down = buttons & 1 != 0;
        let pressed = down && !self.prev_down;
        self.prev_down = down;
        let n = self.sets.len();
        let select = |this: &mut Self, to: (usize, usize), sounds: &mut Vec<&'static str>, action: &mut Action| {
            if to == this.sel { return }
            if to.0 != this.sel.0 { sounds.push("select-expand"); *action = Action::Preview } else { sounds.push("select-difficulty") }
            this.sel = to;
        };
        for &k in keys {
            let (s, d) = self.sel;
            match k {
                'd' => { let to = if d + 1 < self.sets[s].len() { (s, d + 1) } else { ((s + 1) % n, 0) }; select(self, to, &mut sounds, &mut action) }
                'u' => { let to = if d > 0 { (s, d - 1) } else { let p = (s + n - 1) % n; (p, self.sets[p].len() - 1) }; select(self, to, &mut sounds, &mut action) }
                'r' => select(self, ((s + 1) % n, 0), &mut sounds, &mut action),
                'l' => select(self, ((s + n - 1) % n, 0), &mut sounds, &mut action),
                '\n' => { sounds.push("menuhit"); action = Action::Play }
                '\x1b' => { sounds.push("menuback"); action = Action::Back }
                _ => {}
            }
        }
        // click a panel: select it; click the selected one again: play
        if pressed && action == Action::None && mouse.0 >= (w as f32 / ratio - 382.0) * ratio {
            let i = ((mouse.1 / ratio - 240.0) / SPACING + self.scroll).round();
            if let Some(r) = (i >= 0.0).then(|| self.rows().get(i as usize).copied()).flatten() {
                if r == self.sel { sounds.push("menuhit"); action = Action::Play } else { select(self, r, &mut sounds, &mut action) }
            }
        }
        let target = self.row_of(self.sel) as f32;
        self.scroll += (target - self.scroll) * (1.0 - 0.9f32.powf(dt as f32 / (1000.0 / 60.0)));
        self.inputs.push(Input { t: now as i32, x: mouse.0, y: mouse.1, keys: raw });
        let cut = self.inputs.partition_point(|i| (i.t as f64) < now - 700.0);
        self.inputs.drain(..cut.saturating_sub(1));
        (sounds, action)
    }

    /// Panel left edge: rows curve right with their distance `d` (rows) from the screen centre, collapsed sets sit further right
    /// (fitted to the reference screenshot: selected at vw-382, +4/+12/+22 for d = 1/2/3, collapsed +55).
    fn panel_x(vw: f32, d: f32, collapsed: bool) -> f32 { vw - 382.0 + 2.5 * d * d + if collapsed { 55.0 } else { 0.0 } }

    /// `s` rendered once at `px` as white coverage, cached (the GPU keeps the texture while the Arc lives).
    fn text_img(&mut self, s: &str, px: f32, bold: bool) -> Option<Arc<Image>> {
        let key = (s.to_string(), (px * 4.0) as u32, bold);
        if let Some(i) = self.text.get(&key) { return Some(i.clone()) }
        let img = Arc::new(text_image(self.fonts[bold as usize].as_ref()?, s, px)?);
        self.text.insert(key, img.clone());
        Some(img)
    }

    /// Text of `size` (field units, scaled by `ratio`) with its line box CentreLeft at (x, y) px.
    fn text(&mut self, cv: &mut Canvas, s: &str, x: f32, y: f32, size: f32, ratio: f32, bold: bool, rgb: [f32; 3]) {
        if s.is_empty() { return }
        let Some(img) = self.text_img(s, size * ratio * TEXT_SCALE, bold) else { return };
        let (iw, ih) = (img.w as f32, img.h as f32);
        cv.cmds.push(Cmd::Sprite { img, cx: x.round() + iw / 2.0, cy: (y - ih / 2.0).round() + ih / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: rgb.map(|v| v / 255.0), alpha: 1.0, additive: false });
    }

    pub fn draw(&mut self, now: f64, (w, h): (usize, usize), sprites: &Sprites) -> Canvas {
        let ratio = h as f32 / 480.0;
        let vw = w as f32 / ratio;
        let mut cv = Canvas::new(w, h, 0);
        let s = (w as f32 / self.bg.w as f32).max(h as f32 / self.bg.h as f32);
        cv.cmds.push(Cmd::Sprite { img: self.bg.clone(), cx: w as f32 / 2.0, cy: h as f32 / 2.0, w: self.bg.w as f32 * s, h: self.bg.h as f32 * s, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false });
        let (pw, ph) = (self.panel.img.w as f32 / self.panel.scale as f32 * 0.625, self.panel.img.h as f32 / self.panel.scale as f32 * 0.625);
        for (i, (si, di)) in self.rows().into_iter().enumerate() {
            let y = 240.0 + (i as f32 - self.scroll) * SPACING;
            if y < -ph || y > 480.0 + ph { continue }
            let (selected, expanded) = ((si, di) == self.sel, si == self.sel.0);
            let x = Self::panel_x(vw, (y - 240.0) / SPACING, !expanded);
            let (rgb, a) = if selected { ((255, 255, 255), 220.0) } else if expanded { ((0, 150, 236), 240.0) } else { ((235, 73, 153), 240.0) };
            blit(&mut cv, &self.panel, (x + pw / 2.0) * ratio, y * ratio, ratio, 0.625, rgb, a / 255.0);
            let d = &self.sets[si][di];
            let (title, by, version) = (d.title.clone(), format!("{} // {}", d.artist, d.creator), d.version.clone());
            let tc = if selected { [0.0; 3] } else { [255.0; 3] };
            self.text(&mut cv, &title, (x + 5.0) * ratio, (y - 16.0) * ratio, 16.0, ratio, false, tc);
            self.text(&mut cv, &by, (x + 6.0) * ratio, (y - 4.0) * ratio, 12.0, ratio, false, tc);
            if expanded { self.text(&mut cv, &version, (x + 6.0) * ratio, (y + 7.0) * ratio, 12.0, ratio, true, tc) }
        }
        if let Some(t) = &self.top {
            let (tw, th) = (t.img.w as f32 / t.scale as f32 * 0.625, t.img.h as f32 / t.scale as f32 * 0.625);
            blit(&mut cv, t, tw / 2.0 * ratio, th / 2.0 * ratio, ratio, 0.625, (255, 255, 255), 1.0);
        }
        if let Some(b) = &self.bottom {
            let (bw, bh) = (b.img.w as f32 / b.scale as f32 * 0.625, b.img.h as f32 / b.scale as f32 * 0.625);
            blit(&mut cv, b, bw / 2.0 * ratio, (480.0 - bh / 2.0) * ratio, ratio, 0.625, (255, 255, 255), 1.0);
        }
        if let Some(d) = self.selected() {
            let (head, by) = (format!("{} - {} [{}]", d.artist, d.title, d.version), format!("Mapped by {}", d.creator));
            self.text(&mut cv, &head, 5.0 * ratio, 9.0 * ratio, 20.0, ratio, false, [255.0; 3]);
            self.text(&mut cv, &by, 5.0 * ratio, 24.0 * ratio, 14.0, ratio, false, [255.0; 3]);
        } else {
            self.text(&mut cv, "No beatmaps in Songs/", 5.0 * ratio, 9.0 * ratio, 20.0, ratio, false, [255.0; 3]);
        }
        draw_cursor_inputs(&mut cv, sprites, &self.inputs, now as i32, ratio, |x, y| (x, y));
        cv
    }
}

/// `s` at `px` as white coverage (alpha = glyph coverage), line box from the ascent down.
pub(crate) fn text_image(font: &fontdue::Font, s: &str, px: f32) -> Option<Image> {
    let lm = font.horizontal_line_metrics(px)?;
    let (asc, ih) = (lm.ascent.ceil() as i32, (lm.ascent - lm.descent).ceil() as usize + 1);
    let iw = s.chars().map(|c| font.metrics(c, px).advance_width).sum::<f32>().ceil() as usize + 2;
    let mut rgba = vec![0u8; iw * ih * 4];
    for p in rgba.chunks_mut(4) { p[..3].fill(255) }
    let mut x = 0.0f32;
    for c in s.chars() {
        let (m, bmp) = font.rasterize(c, px);
        let (gx, gy) = (x as i32 + m.xmin, asc - m.ymin - m.height as i32);
        for yy in 0..m.height { for xx in 0..m.width {
            let (tx, ty) = (gx + xx as i32, gy + yy as i32);
            if tx >= 0 && ty >= 0 && (tx as usize) < iw && (ty as usize) < ih { let a = &mut rgba[(ty as usize * iw + tx as usize) * 4 + 3]; *a = (*a).max(bmp[yy * m.width + xx]) }
        } }
        x += m.advance_width;
    }
    Some(Image { w: iw as u32, h: ih as u32, rgba })
}

/// `text_image` lines split at '\n' and word-wrapped to `max` px, stacked top to bottom.
pub(crate) fn wrapped_text(font: &fontdue::Font, s: &str, px: f32, max: Option<f32>) -> Option<Image> {
    let mut lines = vec![];
    for para in s.split('\n') {
        let mut cur = String::new();
        for word in para.split(' ') {
            let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            let wpx: f32 = cand.chars().map(|c| font.metrics(c, px).advance_width).sum();
            if max.is_some_and(|m| wpx > m) && !cur.is_empty() { lines.push(std::mem::replace(&mut cur, word.to_string())) } else { cur = cand }
        }
        lines.push(cur);
    }
    let imgs: Vec<Image> = lines.iter().filter_map(|l| text_image(font, if l.is_empty() { " " } else { l }, px)).collect();
    let (w, hh) = (imgs.iter().map(|i| i.w).max()?, imgs.iter().map(|i| i.h).sum::<u32>());
    let mut rgba = vec![255u8; (w * hh * 4) as usize];
    for p in rgba.chunks_mut(4) { p[3] = 0 }
    let mut y0 = 0;
    for im in &imgs {
        for y in 0..im.h { let d = ((y0 + y) * w * 4) as usize; let s = (y * im.w * 4) as usize; rgba[d..d + (im.w * 4) as usize].copy_from_slice(&im.rgba[s..s + (im.w * 4) as usize]) }
        y0 += im.h;
    }
    Some(Image { w, h: hh, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_expand_only_the_selected_set() {
        let d = |v: &str| Diff { path: PathBuf::new(), title: String::new(), artist: String::new(), creator: String::new(), version: v.into() };
        let sets = vec![vec![d("a"), d("b")], vec![d("c"), d("d"), d("e")]];
        let s = SongSelect { sets, sel: (1, 2), panel: Sp { img: Arc::new(Image { w: 1, h: 1, rgba: vec![0; 4] }), scale: 1 }, top: None, bottom: None,
            bg: Arc::new(Image { w: 1, h: 1, rgba: vec![0; 4] }), fonts: [None, None], text: HashMap::new(), scroll: 0.0, prev_down: false, prev_t: 0.0, inputs: vec![] };
        assert_eq!(s.rows(), vec![(0, 0), (1, 0), (1, 1), (1, 2)]);
        assert_eq!(s.row_of((1, 2)), 3);
    }
}
