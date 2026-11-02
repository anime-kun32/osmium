//! Title screen / main menu (main menu, logo visualiser and music controls).
//! Field 10 coordinates are 640x480 units with the origin at the window centre (`x * ratio`, ratio = h / 480); sprites use the usual 0.625 scale.
//! Nothing of the online side (profile panel, osu!direct, tips, news) is ported.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{blit, blit_mode, draw_cursor_inputs, ease_out, Sp, Sprites};
use osu_assets::{Image, Resources, SkinLookup};
use osu_beatmap::{judge::Input, Beatmap};
use std::{path::{Path, PathBuf}, sync::Arc};

pub const BARS: usize = 1024;
const IDLE_MS: f64 = 6000.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tier { Main, Play }

/// What the menu wants the caller to do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action { None, Solo, Exit, Prev, Next, TogglePause, Stop }

/// The track playing behind the menu.
pub struct Track { pub path: PathBuf, pub bm: Beatmap, pub pcm: Arc<Vec<f32>>, pub preview_ms: f64 }

/// One .osu per beatmap set folder.
pub fn scan_maps(songs: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(songs).into_iter().flatten().flatten().filter(|e| e.path().is_dir())
        .filter_map(|d| { let mut f: Vec<PathBuf> = std::fs::read_dir(d.path()).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "osu")).collect(); f.sort(); f.into_iter().next() }).collect();
    v.sort();
    v
}

pub fn load_track(path: &Path) -> Option<Track> {
    let bm = osu_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(path).ok()?));
    let pcm = osu_audio::decode_music(&path.parent()?.join(bm.general.get("AudioFilename")?))?;
    let preview_ms = bm.general.get("PreviewTime").and_then(|v| v.trim().parse::<f64>().ok()).filter(|&p| p > 0.0).unwrap_or(pcm.len() as f64 / 2.0 / 44.1 * 0.4);
    Some(Track { path: path.to_path_buf(), bm, pcm, preview_ms })
}

/// Everything the menu reads from the audio side each frame.
pub struct Audio<'a> { pub track: Option<&'a Track>, pub song_ms: f64, pub playing: bool }

pub struct MenuSprites { logo: Sp, shock: Sp, flash: Option<Sp>, copyright: Option<Sp>, buttons: Vec<(&'static str, Tier, f32, Sp, Sp)>, bg: Arc<Image> }

impl MenuSprites {
    /// `bg_index` 1..=7: the `menu-background-N` JPEG used behind everything.
    pub fn load(skin: &SkinLookup, res: &[&Resources], bg_index: u32) -> Option<Self> {
        let get = |n: &str| skin.find(n).map(|f| Sp { img: Arc::new(f.img), scale: f.scale });
        let btn = |n: &'static str, t: Tier, y: f32| Some((n, t, y, get(&format!("menu-button-{n}"))?, get(&format!("menu-button-{n}-over"))?));
        let bg = res.iter().find_map(|r| r.image_any(&format!("menu-background-{bg_index}")).or_else(|| r.image_any("menu-background")))?;
        Some(Self {
            logo: get("menu-osu")?, shock: get("menu-osu-shockwave")?, flash: get("menu-flash"), copyright: get("menu-copyright"),
            buttons: [btn("play", Tier::Main, -125.0), btn("edit", Tier::Main, -60.0), btn("options", Tier::Main, 5.0), btn("exit", Tier::Main, 70.0),
                btn("freeplay", Tier::Play, -92.5), btn("multiplayer", Tier::Play, -27.5), btn("back", Tier::Play, 37.5)].into_iter().collect::<Option<Vec<_>>>()?,
            bg: Arc::new(bg),
        })
    }
}

struct Btn { vis: bool, since: f64, fade_in: f64, slide: f64, from_dx: f32, hover: f32 }

pub struct Menu {
    sp: MenuSprites,
    pub tier: Tier,
    idle: bool,
    last_active: f64,
    logo_x: (f32, f32, f64, f64), // from, to, start ms, duration
    pop: f32,
    btn: Vec<Btn>,
    bars: Vec<f32>,
    fft_off: usize,
    off_acc: f64,
    v: f32,
    avg: f32,
    beat: i64,
    shocks: Vec<(f64, f32)>,
    flashes: [(f64, f32, f64); 2],
    prev_mouse: (f32, f32),
    prev_down: bool,
    prev_t: f64,
    hover_logo: bool,
    inputs: Vec<Input>,
    exit_at: Option<f64>,
    /// last played music level (0..1), for the kiai-less glow
    level_smooth: f32,
}

fn tw(from: f32, to: f32, t0: f64, dur: f64, now: f64) -> f32 { from + (to - from) * ease_out(((now - t0) / dur.max(1.0)) as f32) }

fn fft2048(x: &mut [(f32, f32)]) {
    let n = x.len();
    let mut j = 0;
    for i in 1..n { let mut bit = n >> 1; while j & bit != 0 { j ^= bit; bit >>= 1 } j ^= bit; if i < j { x.swap(i, j) } }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for s in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (x[s + k], x[s + k + len / 2]);
                let t = (b.0 * cr - b.1 * ci, b.0 * ci + b.1 * cr);
                x[s + k] = (a.0 + t.0, a.1 + t.1);
                x[s + k + len / 2] = (a.0 - t.0, a.1 - t.1);
                (cr, ci) = (cr * wr - ci * wi, cr * wi + ci * wr);
            }
        }
        len <<= 1;
    }
}

/// 1024 FFT magnitudes (0..~1) of the 2048 mono samples ending at `song_ms` (BASS `FFT2048`: Hann window).
pub fn spectrum(pcm: &[f32], song_ms: f64) -> Vec<f32> {
    let end = (song_ms * 44.1) as i64;
    let mut x: Vec<(f32, f32)> = (0..2048i64).map(|i| {
        let s = end - 2048 + i;
        let m = if s >= 0 && (s as usize) * 2 + 1 < pcm.len() { (pcm[s as usize * 2] + pcm[s as usize * 2 + 1]) * 0.5 } else { 0.0 };
        (m * (0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / 2047.0).cos()), 0.0)
    }).collect();
    fft2048(&mut x);
    x[..1024].iter().map(|c| (c.0 * c.0 + c.1 * c.1).sqrt() / 512.0).collect()
}

/// Peak |sample| of left / right over the 20 ms before `song_ms` (BASS `ChannelGetLevel`).
pub fn levels(pcm: &[f32], song_ms: f64) -> (f32, f32) {
    let end = ((song_ms * 44.1) as i64).max(0) as usize;
    let start = end.saturating_sub(882);
    let (mut l, mut r) = (0f32, 0f32);
    for s in start..end { if s * 2 + 1 < pcm.len() { l = l.max(pcm[s * 2].abs()); r = r.max(pcm[s * 2 + 1].abs()) } }
    (l, r)
}

/// (phase 0..1 within the beat, beat index, beat length ms) from the map's uninherited timing points.
pub fn beat(bm: &Beatmap, song_ms: f64) -> Option<(f32, i64, f64)> {
    let tp = bm.timing_points.iter().filter(|p| p.uninherited && p.beat_length > 0.0).rev().find(|p| p.time <= song_ms).or_else(|| bm.timing_points.iter().find(|p| p.uninherited && p.beat_length > 0.0))?;
    let b = (song_ms - tp.time) / tp.beat_length;
    Some(((b - b.floor()) as f32, b.floor() as i64, tp.beat_length))
}

impl Menu {
    pub fn new(sp: MenuSprites, now: f64) -> Self {
        let btn = sp.buttons.iter().map(|_| Btn { vis: false, since: now, fade_in: 0.0, slide: 0.0, from_dx: 0.0, hover: 0.0 }).collect();
        Self { sp, tier: Tier::Main, idle: true, last_active: 0.0, logo_x: (0.0, 0.0, now, 1.0), pop: 0.0, btn, bars: vec![0.0; BARS], fft_off: 0, off_acc: 0.0, v: 0.0, avg: 0.0, beat: i64::MIN,
            shocks: vec![], flashes: [(f64::MIN, 0.0, 300.0); 2], prev_mouse: (f32::NAN, 0.0), prev_down: false, prev_t: now, hover_logo: false, inputs: vec![], exit_at: None, level_smooth: 0.0 }
    }

    fn logo_x_at(&self, now: f64) -> f32 { tw(self.logo_x.0, self.logo_x.1, self.logo_x.2, self.logo_x.3, now) }

    fn show_tier(&mut self, now: f64, forward: bool, instant: bool) {
        let tier = self.tier;
        for (i, b) in self.btn.iter_mut().enumerate() {
            let on = self.sp.buttons[i].1 == tier;
            if on && !self.idle { *b = Btn { vis: true, since: now, fade_in: 80.0, slide: 200.0, from_dx: if forward { 15.0 } else { -30.0 }, hover: 0.0 } }
            else if b.vis { *b = Btn { vis: false, since: now, fade_in: if instant { 0.0 } else { 160.0 }, slide: 0.0, from_dx: 0.0, hover: 0.0 } }
        }
    }

    fn set_idle(&mut self, idle: bool, now: f64) {
        if self.idle == idle { return }
        self.idle = idle;
        let x = self.logo_x_at(now);
        if idle {
            self.logo_x = (x, 0.0, now, 2000.0);
            for b in self.btn.iter_mut().filter(|b| b.vis) { *b = Btn { vis: false, since: now, fade_in: 500.0, slide: 0.0, from_dx: 0.0, hover: 0.0 } }
        } else {
            self.logo_x = (x, -120.0, now, 400.0);
            let tier = self.tier;
            for (i, b) in self.btn.iter_mut().enumerate() {
                if self.sp.buttons[i].1 == tier { *b = Btn { vis: true, since: now, fade_in: 350.0, slide: 400.0, from_dx: -100.0, hover: 0.0 } }
            }
        }
    }

    fn goto(&mut self, tier: Tier, now: f64) {
        if self.tier == tier { return }
        let forward = tier == Tier::Play;
        self.tier = tier;
        self.show_tier(now, forward, false);
    }

    /// Button state at `now`: (alpha, dx).
    fn btn_vis(&self, i: usize, now: f64) -> (f32, f32) {
        let b = &self.btn[i];
        let t = now - b.since;
        if b.vis { ((t / b.fade_in.max(1.0)).clamp(0.0, 1.0) as f32, b.from_dx * (1.0 - ease_out((t / b.slide.max(1.0)) as f32))) }
        else { (1.0 - (t / b.fade_in.max(1.0)).clamp(0.0, 1.0) as f32, 0.0) }
    }

    /// Advance the menu to `now` (ms of wall time). `mouse` in window pixels, `down` = left button, `keys` = characters pressed this frame (p, e, o, q, `\x1b` for escape).
    /// Returns the sounds to play and the requested action.
    pub fn update(&mut self, now: f64, mouse: (f32, f32), down: bool, keys: &[char], (w, h): (usize, usize), audio: &Audio) -> (Vec<&'static str>, Action) {
        let ratio = h as f32 / 480.0;
        let dt = (now - self.prev_t).clamp(0.0, 100.0);
        let dtf = (dt / (1000.0 / 60.0)) as f32;
        self.prev_t = now;
        let mut sounds = vec![];
        let mut action = Action::None;
        // activity: the mouse moved more than 5 px per frame or something was clicked
        let moved = self.prev_mouse.0.is_finite() && ((mouse.0 - self.prev_mouse.0).powi(2) + (mouse.1 - self.prev_mouse.1).powi(2)).sqrt() > 5.0 * dtf.max(0.2);
        if moved { self.last_active = now }
        let pressed = down && !self.prev_down;
        if pressed { self.last_active = now }
        if self.last_active > 0.0 { self.set_idle(now - self.last_active > IDLE_MS, now) }
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let lx = self.logo_x_at(now);
        // hover pop of the logo
        let logo_scale = 0.625 * (1.05 + self.pop);
        let (dx, dy) = (mouse.0 - (cx + lx * ratio), mouse.1 - cy);
        self.hover_logo = (dx * dx + dy * dy).sqrt() < logo_scale / 0.625 * 150.0 * ratio;
        self.pop = if self.hover_logo || self.pop < 0.0 { (self.pop + 0.012 * dtf).min(0.1) } else { (self.pop - 0.012 * dtf).max(0.0) };
        if self.exit_at.is_some() { self.pop -= 0.003 * dtf * 16.0 }
        let click_btn = |n: &str| -> &'static str { match n { "play" => "menu-play-click", "edit" => "menu-edit-click", "freeplay" => "menu-freeplay-click", "multiplayer" => "menu-multiplayer-click", "back" => "menuback", _ => "menuhit" } };
        let activate = |this: &mut Self, name: &str, now: f64, sounds: &mut Vec<&'static str>, action: &mut Action| {
            sounds.push(click_btn(name));
            match name {
                "play" => this.goto(Tier::Play, now),
                "back" => this.goto(Tier::Main, now),
                "freeplay" => *action = Action::Solo,
                "exit" => { this.exit_at = Some(now); *action = Action::Exit }
                _ => {} // edit / options / multiplayer: not available
            }
        };
        // buttons: hover + click (front-most first)
        let mut clicked_btn = None;
        for i in (0..self.btn.len()).rev() {
            let (a, ox) = self.btn_vis(i, now);
            let (_, tier, y, s, _) = &self.sp.buttons[i];
            let on = self.btn[i].vis && *tier == self.tier && a > 0.3;
            let x0 = cx + (-100.0 + ox + self.btn[i].hover * 20.0) * ratio;
            let (bw, bh) = (s.img.w as f32 / s.scale as f32 * 0.625 * ratio, s.img.h as f32 / s.scale as f32 * 0.625 * ratio);
            let inside = on && mouse.0 >= x0 && mouse.0 < x0 + bw && mouse.1 >= cy + y * ratio && mouse.1 < cy + y * ratio + bh;
            let target = if inside { 1.0 } else { 0.0 };
            self.btn[i].hover += (target - self.btn[i].hover) * (1.0 - 0.5f32.powf(dtf * 2.0)).clamp(0.0, 1.0);
            if inside && pressed && clicked_btn.is_none() { clicked_btn = Some(i) }
        }
        let logo_hit = self.hover_logo && pressed && clicked_btn.is_none();
        if let Some(i) = clicked_btn { let n = self.sp.buttons[i].0; activate(self, n, now, &mut sounds, &mut action) }
        else if logo_hit {
            self.pop -= 0.08;
            if self.idle { sounds.push("menuhit"); self.last_active = now; self.set_idle(false, now) }
            else { let n = if self.tier == Tier::Main { "play" } else { "freeplay" }; activate(self, n, now, &mut sounds, &mut action) }
        }
        for k in keys {
            if self.tier == Tier::Main {
                match k { 'p' => activate(self, "play", now, &mut sounds, &mut action), 'e' => activate(self, "edit", now, &mut sounds, &mut action), 'o' => activate(self, "options", now, &mut sounds, &mut action), 'q' | '\x1b' => activate(self, "exit", now, &mut sounds, &mut action), _ => {} }
            } else { match k { 'p' => activate(self, "freeplay", now, &mut sounds, &mut action), '\x1b' => activate(self, "back", now, &mut sounds, &mut action), _ => {} } }
        }
        // top-right music controls: prev, play, pause, stop, next
        if pressed {
            let vw = w as f32 / ratio;
            for (k, act) in [(136.0, Action::Prev), (116.0, Action::TogglePause), (96.0, Action::TogglePause), (76.0, Action::Stop), (56.0, Action::Next)] {
                let (ix, iy) = ((vw - k) * ratio, 11.0 * ratio);
                if (mouse.0 - ix).abs() < 9.0 * ratio && (mouse.1 - iy).abs() < 9.0 * ratio { sounds.push("click-short-confirm"); action = act }
            }
        }
        self.prev_mouse = mouse;
        self.prev_down = down;

        // --- audio reactive part ---
        let (mut phase, mut bidx, mut blen, mut lvl, mut lr) = (0.5f32, 0i64, 500.0f64, 0.0f32, (0.0f32, 0.0f32));
        if let (Some(tr), true) = (audio.track, audio.playing) {
            if let Some((p, i, l)) = beat(&tr.bm, audio.song_ms) { (phase, bidx, blen) = (p, i, l) }
            lr = levels(&tr.pcm, audio.song_ms);
            lvl = (lr.0 + lr.1) * 0.5 * 0.8;
            // spectrum bars: rotate the read offset by 50 bins every 10 ms, bars rise instantly and decay by 0.95 per frame
            let fft = spectrum(&tr.pcm, audio.song_ms);
            self.off_acc += dt;
            let steps = (self.off_acc / 10.0) as usize;
            self.off_acc -= steps as f64 * 10.0;
            let d = 0.95f64.powf(dt / (1000.0 / 60.0)) as f32;
            for i in 0..BARS { let b = BARS - 1 - i; let src = fft[(i + self.fft_off) % BARS] * 3.0; self.bars[b] = (self.bars[b].max(src) * d).min(1.5) }
            self.fft_off = (self.fft_off + 50 * steps) % BARS;
        } else {
            let d = 0.95f64.powf(dt / (1000.0 / 60.0)) as f32;
            for b in self.bars.iter_mut() { *b *= d }
        }
        // logo beat value (`num13`): beat phase mixed with how far the current level is above its running average
        let num15 = 1.0 - (lvl - self.avg) / 0.5;
        let target = (1.0 - (phase * 0.5 + num15 * 0.5)).clamp(0.0, 1.0);
        let k = 0.5f32.powf(dtf);
        self.v = self.v * k + target * (1.0 - k);
        self.avg = self.avg * 0.9 + 0.1 * lvl;
        self.level_smooth = self.level_smooth * 0.8 + 0.2 * (0.6 + ((lr.0 + lr.1) * 0.5 - 0.46).clamp(0.0, 1.0) * 0.4);
        if audio.playing && audio.track.is_some() && bidx != self.beat {
            if self.beat != i64::MIN { self.shocks.push((now, self.level_smooth)) }
            let side = (bidx.rem_euclid(2)) as usize;
            let l = if side == 0 { lr.0 } else { lr.1 };
            self.flashes[side] = (now, ((2.0 * l * 32768.0 - 20000.0) / 45536.0).clamp(0.0, 1.0) / 2.0, blen.max(300.0));
            self.beat = bidx;
        }
        self.shocks.retain(|s| now - s.0 < 1000.0);
        // cursor history
        self.inputs.push(Input { t: now as i32, x: mouse.0, y: mouse.1, keys: down as i32 });
        let cut = self.inputs.partition_point(|i| (i.t as f64) < now - 700.0);
        self.inputs.drain(..cut.saturating_sub(1));
        (sounds, action)
    }

    /// Fade-out progress once Exit was chosen (0..1).
    pub fn exit_progress(&self, now: f64) -> Option<f32> { self.exit_at.map(|t| ((now - t) / 800.0).clamp(0.0, 1.0) as f32) }

    pub fn render(&self, now: f64, size: (usize, usize), sprites: &Sprites) -> Vec<u32> { self.draw(now, size, sprites).raster() }

    /// Draw list for the frame (execute with `Canvas::raster` or the GPU backend).
    pub fn draw(&self, now: f64, (w, h): (usize, usize), sprites: &Sprites) -> Canvas {
        let ratio = h as f32 / 480.0;
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let mut cv = Canvas::new(w, h, 0);
        // background: cover-fit the JPEG
        let bg = &self.sp.bg;
        let s = (w as f32 / bg.w as f32).max(h as f32 / bg.h as f32);
        stretch(&mut cv, bg, cx, cy, bg.w as f32 * s, bg.h as f32 * s, false, 1.0, false);
        let lx = self.logo_x_at(now);
        let (lcx, lcy) = (cx + lx * ratio, cy);
        let pop = self.pop;
        let logo_s = 1.05 + pop - 0.05 * self.v;
        // edge flashes
        if let Some(f) = &self.sp.flash {
            for (side, &(t0, lvl, dur)) in self.flashes.iter().enumerate() {
                let t = now - t0;
                let a = if t < 64.0 { lvl * (t / 64.0) as f32 } else { lvl * (1.0 - ((t - 64.0) / (dur - 64.0)).clamp(0.0, 1.0) as f32).powi(2) };
                if a <= 0.001 { continue }
                let fw = f.img.w as f32 / f.scale as f32 * 0.625 * ratio;
                let (px, flip) = if side == 0 { (fw / 2.0, true) } else { (w as f32 - fw / 2.0, false) };
                // Y scale 4 so the 192 px tall image covers the screen height
                stretch(&mut cv, &f.img, px, cy, fw, h as f32, flip, a, true);
            }
        }
        // visualiser bars around the logo
        let base_a = (1.0 - lx / -120.0 * 0.7) * 0.7;
        let radius = (1.05 + 0.03 * (1.0 - self.v) + pop) * 150.0 * ratio;
        for (i, &lv) in self.bars.iter().enumerate() {
            if lv < 0.01 { continue }
            let a = (base_a * 0.4 * ((lv - 0.04) / 0.08).clamp(0.0, 1.0)).max(0.0);
            if a <= 0.0 { continue }
            let ang = std::f32::consts::TAU * (0.4 + i as f32 / BARS as f32 * 4.0);
            let (c, s) = (ang.cos(), ang.sin());
            let len = lv * 115.0 * 0.625 * ratio;
            let (x0, y0) = (lcx + c * radius, lcy + s * radius);
            line_add(&mut cv, x0, y0, x0 + c * len, y0 + s * len, (128, 128, 160), a);
        }
        // buttons (behind the logo)
        for i in 0..self.btn.len() {
            let (a, ox) = self.btn_vis(i, now);
            if a <= 0.0 { continue }
            let (_, _, y, s, over) = &self.sp.buttons[i];
            let hov = self.btn[i].hover;
            let (bw, bh) = (s.img.w as f32 / s.scale as f32 * 0.625 * ratio, s.img.h as f32 / s.scale as f32 * 0.625 * ratio);
            let x0 = cx + (-100.0 + ox + hov * 20.0) * ratio;
            let (px, py) = (x0 + bw / 2.0, cy + y * ratio + bh / 2.0);
            blit(&mut cv, s, px, py, ratio, 0.625, (255, 255, 255), a * (1.0 - hov));
            blit(&mut cv, over, px, py, ratio, 0.625, (255, 255, 255), a * hov);
        }
        // shockwaves + logo
        for &(t0, lvl) in &self.shocks {
            let f = ((now - t0) / 1000.0) as f32;
            let sc = logo_s * (1.0 + 0.4 * ease_out(f));
            blit_mode(&mut cv, &self.sp.shock, lcx, lcy, ratio, 0.625 * sc, (255, 255, 255), 0.1 * lvl * (1.0 - f), true);
        }
        let exit_fade = self.exit_progress(now).unwrap_or(0.0);
        blit(&mut cv, &self.sp.logo, lcx, lcy, ratio, 0.625 * logo_s, (255, 255, 255), 1.0 - exit_fade);
        // top / bottom bars (black, alpha 0.4) + footer logo
        shade(&mut cv, 0, (54.0 * ratio) as usize, 0.4);
        shade(&mut cv, h.saturating_sub((54.0 * ratio) as usize), h, 0.4);
        if let Some(c) = &self.sp.copyright {
            let (cw, ch) = (c.img.w as f32 / c.scale as f32 * 0.625 * ratio, c.img.h as f32 / c.scale as f32 * 0.625 * ratio);
            blit(&mut cv, c, 2.0 * ratio + cw / 2.0, h as f32 - 2.0 * ratio - ch / 2.0, ratio, 0.625, (255, 255, 255), 1.0);
        }
        // music controls
        let vw = w as f32 / ratio;
        for (k, kind) in [(136.0, 0), (116.0, 1), (96.0, 2), (76.0, 3), (56.0, 4)] { icon(&mut cv, kind, (vw - k) * ratio, 11.0 * ratio, 7.0 * ratio) }
        // cursor
        draw_cursor_inputs(&mut cv, sprites, &self.inputs, now as i32, ratio, |x, y| (x, y));
        if exit_fade > 0.0 { shade(&mut cv, 0, h, exit_fade) }
        cv
    }
}

/// `img` stretched to `dw` x `dh` px centred at (cx, cy), optionally mirrored horizontally.
fn stretch(cv: &mut Canvas, img: &Arc<Image>, cx: f32, cy: f32, dw: f32, dh: f32, mirror: bool, alpha: f32, additive: bool) {
    let uv = if mirror { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] };
    cv.cmds.push(Cmd::Sprite { img: img.clone(), cx, cy, w: dw, h: dh, ang: 0.0, uv, tint: [1.0; 3], alpha, additive });
}

/// 1 px additive line.
fn line_add(cv: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, rgb: (u8, u8, u8), a: f32) {
    let len = (x1 - x0).hypot(y1 - y0).max(1e-3);
    let (nx, ny) = (-(y1 - y0) / len * 0.5, (x1 - x0) / len * 0.5);
    let (p, q, r, s) = ((x0 + nx, y0 + ny), (x1 + nx, y1 + ny), (x1 - nx, y1 - ny), (x0 - nx, y0 - ny));
    cv.cmds.push(Cmd::Tris { pts: vec![p, q, r, p, r, s], rgb: [rgb.0, rgb.1, rgb.2].map(f32::from), alpha: a, additive: true });
}

/// Black overlay with alpha over rows `y0..y1`.
fn shade(cv: &mut Canvas, y0: usize, y1: usize, a: f32) { let w = cv.w as f32; cv.rect(0.0, y0 as f32, w, y1 as f32, [0.0; 3], a, false) }

/// Tiny white glyphs for the music controls: 0 prev, 1 play, 2 pause, 3 stop, 4 next.
fn icon(cv: &mut Canvas, kind: i32, cx: f32, cy: f32, r: f32) {
    // shapes in -1..1 units: right/left-pointing triangles 1.5 wide, bars
    let p = |u: f32, v: f32| (cx + u * r, cy + v * r);
    let tri_r = |x0: f32| [p(x0, -1.0), p(x0 + 1.5, 0.0), p(x0, 1.0)];
    let tri_l = |x1: f32| [p(x1, -1.0), p(x1 - 1.5, 0.0), p(x1, 1.0)];
    let rect = |u0: f32, v0: f32, u1: f32, v1: f32| [p(u0, v0), p(u1, v0), p(u1, v1), p(u0, v0), p(u1, v1), p(u0, v1)];
    let pts: Vec<(f32, f32)> = match kind {
        0 => [&tri_l(0.9)[..], &rect(-1.0, -1.0, -0.7, 1.0)].concat(),
        1 => tri_r(-0.6).to_vec(),
        2 => [rect(-0.7, -0.9, -0.2, 0.9), rect(0.2, -0.9, 0.7, 0.9)].concat(),
        3 => rect(-0.8, -0.8, 0.8, 0.8).to_vec(),
        _ => [&tri_r(-0.9)[..], &rect(0.7, -1.0, 1.0, 1.0)].concat(),
    };
    cv.cmds.push(Cmd::Tris { pts, rgb: [255.0; 3], alpha: 1.0, additive: false });
}
