//! The beatmap background during play and its dim. Stable's storyboard update eases a
//! dim percentage each frame by 1/15 of the gap toward `DimLevel` (cfg, default 80), or toward `DimLevel − 30` (min 0; plain `DimLevel`
//! with cfg IHateHavingFun) while "breaking": before first object − preempt, after last object end + the 50 window, inside a `[Events]`
//! break. Kiai start drops it to the break level at once (a flash), eased back.
//! The background manager's brightness = 1 − dim/100; its darkness eases to 1 − brightness by Δ·min(1, frame ratio)·0.1 a frame
//! (0.1 while playing), starting from song select's 0.4, and the sprite is drawn at colour·(1 − darkness),
//! not at all from 0.99. Cover-scaled like song select's.
//! Also draws `crate::title` right above the background, with the same darkness (stable's layer).
//! A combo burst with a dim level below 100 drops it by ceil((dim − break level)·k), k = 0.8 with the ComboBurst option, else 0.4.
//! The storyboard (`PlayBg::sb`, `crate::storyboard`) draws in the same pass (`Player`): when the storyboard dim is under 99%
//! the video and the Background layer over the background image, then (StoryFireInFront) the Foreground group; the Overlay layer goes at
//! `Canvas::overlay`. The background's brightness is also × (1 − video alpha), and when a storyboard sprite uses its file
//! it fades out linearly over 250 ms of wall time from load completion (Player;
//! also run by a Storyboard toggle before that), and back
//! in over 50 ms if the storyboard is toggled off (a new sprite). A pass-state change kicks the dim by 0.2 for storyboards with Pass / Fail layers.
//! Background scaling (cfg ScaleMode): images wider than 1.34 cover the screen; narrower ones fit the height with
//! Letterbox, or with WidescreenConservative (default) while a 4:3 storyboard is shown, else cover.
//! Order (Player's draw): background image, then below 99% dim the video, Background layer and (StoryFireInFront, the default) the
//! foreground layers; the combo-burst layer; the foreground layers when StoryFireInFront is off (at any dim); the song title.
//! Cinema: no Overlay layer. Not ported: break letterbox bars.
use crate::draw::{Canvas, Cmd};
use crate::Scene;
use osm_assets::Image;
use std::sync::Arc;

pub struct PlayBg {
    img: Option<Arc<Image>>,
    level: f32,
    break_level: f32,
    /// breaking before this / after `outro`; `[Events]` breaks
    intro: i32,
    outro: i32,
    breaks: Vec<(i32, i32)>,
    kiai_starts: Vec<i32>,
    /// storyboard dim (percent), background darkness, last song time / wall ms, wall ms of the last 60 Hz tick
    dim: f32,
    dark: f32,
    last: Option<(i32, f64)>,
    tick: f64,
    /// background sprite alpha (fades out while a storyboard replaces it)
    bg_alpha: f32,
    /// Player's loader finished (osmium: `loaded_at` set, before the start jitter); armed once loaded or the storyboard was toggled
    pub loaded: bool,
    armed: bool,
    last_on: Option<bool>,
    /// the start-of-play song title (`crate::title`), drawn in a layer sharing this darkness
    pub title: Option<crate::title::SongTitle>,
    /// song ms the title's timeline starts at (0: the song's start, as in the game; the video export's intro card delays it to the map's)
    pub title_from: i32,
    /// combo-burst kick factor (0.8 with the ComboBurst option, else 0.4)
    pub burst_k: f32,
    pub sb: Option<crate::storyboard::Board>,
    /// cfg ScaleMode: 0 Letterbox, 1 WidescreenConservative, 2 WidescreenAlways
    pub scale_mode: u8,
    /// the background event's offset from the screen centre (640x480 units)
    pub offset: (f32, f32),
    cinema: bool,
    /// the darkness is the game's background manager's (`crate::bg_darkness`; off for video exports)
    shared: bool,
}

impl PlayBg {
    pub fn new(
        img: Option<Arc<Image>>,
        scene: &Scene,
        breaks: Vec<(i32, i32)>,
        dim_level: f64,
        i_hate_fun: bool,
    ) -> Self {
        let has_objs = !scene.objs.is_empty();
        let mut bg = Self {
            img,
            level: 0.0,
            break_level: 0.0,
            intro: if has_objs {
                scene.span.0 - scene.preempt
            } else {
                i32::MAX
            },
            outro: if has_objs {
                scene.span.1 + scene.windows.2
            } else {
                i32::MAX
            },
            breaks,
            kiai_starts: scene.kiai.iter().map(|k| k.0).collect(),
            dim: 0.0,
            dark: 0.4,
            last: None,
            tick: f64::NAN,
            bg_alpha: 1.0,
            loaded: true,
            armed: false,
            last_on: None,
            title: None,
            title_from: 0,
            burst_k: 0.4,
            sb: None,
            scale_mode: 1,
            offset: (0.0, 0.0),
            cinema: scene.mods & crate::modselect::CINEMA != 0,
            shared: false,
        };
        bg.set_level(dim_level, i_hate_fun);
        bg
    }

    /// Take over the game's background manager darkness (`crate::bg_darkness`): start from it, keep it updated.
    pub fn share_darkness(&mut self) {
        (self.shared, self.dark) = (true, crate::bg_darkness())
    }

    /// The dim level (percent; stable's int), also live from the Visual Settings slider.
    pub fn set_level(&mut self, dim_level: f64, i_hate_fun: bool) {
        self.level = dim_level.clamp(0.0, 100.0).trunc() as f32;
        self.break_level = if i_hate_fun {
            self.level
        } else {
            (self.level - 30.0).max(0.0)
        };
    }

    /// Player's pass state at `t` (true at the start); a change fires the storyboard's Passing / Failing triggers and kicks the dim.
    pub fn set_passing(&mut self, passing: bool, t: i32) {
        let Some(b) = self.sb.as_mut().filter(|b| b.passing != passing) else {
            return;
        };
        b.set_passing(passing, t);
        if b.sb.pass_fail && b.enabled {
            self.kick(0.2)
        }
    }

    fn kick(&mut self, k: f32) {
        if self.level != 100.0 {
            self.dim -= ((self.dim - self.break_level) * k.min(1.0)).ceil()
        }
    }

    fn breaking(&self, t: i32) -> bool {
        t <= self.intro || t > self.outro || self.breaks.iter().any(|b| (b.0..=b.1).contains(&t))
    }

    /// One frame at song time `t`, wall ms `now`: steps the dim and puts the background under everything already in `cv`. `bursts`: combo-burst times.
    /// `spinner`: `Scene::spinner_cover`'s alpha; fully faded in, nothing is drawn under the playfield but the song title (Player skips
    /// the background, storyboard and bursts), while fading in on a widescreen window the background darkens toward black.
    pub fn draw(
        &mut self,
        cv: &mut Canvas,
        t: i32,
        now: f64,
        bursts: &[i32],
        spinner: Option<f32>,
    ) {
        let (lt, lnow) = self.last.unwrap_or((t, now));
        if self.kiai_starts.iter().any(|&k| lt < k && k <= t) {
            self.kick(1.0)
        }
        if bursts.iter().any(|&b| lt < b && b <= t) {
            self.kick(self.burst_k)
        }
        let brk = self.breaking(t);
        // the dim steps only on stable's 60 Hz ticks (gate); per drawn frame the kicks vanished in a few ms
        if self.tick.is_nan() {
            self.tick = now - 1000.0 / 60.0
        }
        let ticks = ((now - self.tick) / (1000.0 / 60.0)).floor().max(0.0);
        self.tick += ticks * 1000.0 / 60.0;
        for _ in 0..(ticks as u32).min(60) {
            // above the dim level it eases down to it even in a break
            let target = if brk && self.dim <= self.level + f32::EPSILON {
                self.break_level
            } else {
                self.level
            };
            self.dim += (target - self.dim) / 15.0;
        }
        let sb_dark = self.dim / 100.0;
        let video_a = self
            .sb
            .as_ref()
            .filter(|b| b.video_on)
            .and_then(|b| b.video.as_ref())
            .map_or(0.0, |v| v.alpha(t));
        let want = 1.0 - (1.0 - sb_dark) * (1.0 - video_a);
        let d = want - self.dark;
        self.dark = if d.abs() > 0.001 {
            self.dark + d * ((now - lnow) / (1000.0 / 60.0)).clamp(0.0, 1.0) as f32 * 0.1
        } else {
            want
        };
        self.last = Some((t, now));
        if self.shared {
            crate::set_bg_darkness(self.dark)
        }
        let (w, h) = (cv.w as f32, cv.h as f32);
        // Cinema (watched as a replay) keeps drawing everything
        let spinner = spinner.filter(|_| !self.cinema);
        let covered = spinner == Some(1.0);
        let spin_dark = spinner
            .filter(|&a| a < 1.0 && w * 3.0 > h * 4.0)
            .map(|a| (self.level + a * (100.0 - self.level)) / 100.0);
        // only this frame's: stable raises the storyboard manager's blackness in the draw, and the next update resets it to the dim
        let bg_dark = spin_dark.map_or(self.dark, |s| self.dark.max(s));
        // the title layer copies the storyboard manager's darkness (dim + spinner cover), not the background's: the video doesn't darken it
        let title_dark = spin_dark.map_or(sb_dark, |s| sb_dark.max(s));
        // the combo-burst layer comes out of the playfield's list to go between the storyboard layers
        let bursts: Vec<Cmd> = cv.cmds.drain(cv.bursts.clone()).collect();
        let shift = |i: &mut usize, r: &std::ops::Range<usize>| {
            if *i >= r.end {
                *i -= r.len()
            } else if *i > r.start {
                *i = r.start
            }
        };
        let r = std::mem::replace(&mut cv.bursts, 0..0);
        shift(&mut cv.overlay, &r);
        for c in [cv.cursor.as_mut(), cv.hud.as_mut()].into_iter().flatten() {
            shift(c, &r)
        }
        // Cinema skips the Overlay layer (its draw override drops it)
        if let Some(b) = self.sb.as_mut().filter(|_| !self.cinema) {
            let over = b.layer(2, t, w, h, sb_dark);
            let at = cv.overlay.min(cv.cmds.len());
            for c in [cv.cursor.as_mut(), cv.hud.as_mut()]
                .into_iter()
                .flatten()
                .filter(|c| **c >= at)
            {
                *c += over.len()
            }
            cv.cmds.splice(at..at, over);
        }
        let mut under = vec![];
        let shown = self.sb.as_ref().is_some_and(|b| b.shown());
        let on = self.sb.as_ref().map(|b| b.enabled);
        self.armed |= self.loaded || on.is_some() && self.last_on.is_some_and(|l| Some(l) != on);
        self.last_on = on;
        let hidden = self.armed
            && self
                .sb
                .as_ref()
                .is_some_and(|b| b.enabled && b.sb.replaces_bg);
        let dt = (now - lnow).max(0.0) as f32;
        self.bg_alpha = if hidden {
            self.bg_alpha - dt / 250.0
        } else {
            self.bg_alpha + dt / 50.0
        }
        .clamp(0.0, 1.0);
        if let Some(img) = self
            .img
            .clone()
            .filter(|_| bg_dark < 0.99 && self.bg_alpha > 0.0)
        {
            let (sw, sh) = (w / img.w as f32, h / img.h as f32);
            let narrow = img.w as f32 / img.h as f32 <= 1.34;
            let fit = narrow
                && (self.scale_mode == 0
                    || self.scale_mode == 1
                        && shown
                        && !self.sb.as_ref().is_some_and(|b| b.sb.widescreen));
            let s = if fit { sh } else { sw.max(sh) };
            under.push(Cmd::Sprite {
                cx: w / 2.0 + self.offset.0 * h / 480.0,
                cy: h / 2.0 + self.offset.1 * h / 480.0,
                w: img.w as f32 * s,
                h: img.h as f32 * s,
                img,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0 - bg_dark; 3],
                alpha: self.bg_alpha,
                additive: false,
            });
        }
        let front = self.sb.as_ref().is_none_or(|b| b.sb.fire_in_front);
        if let Some(b) = self.sb.as_mut() {
            // the storyboard's background manager (video + Background layer), and the foreground in front of the bursts, only below 99% dim;
            // the video still advances (stable's `UpdateVideo` runs every update), so it is on the current frame when the dim lifts
            let video = b.video(t, w, h, sb_dark, self.scale_mode).0;
            if sb_dark < 0.99 {
                under.extend(video);
                under.extend(b.layer(0, t, w, h, sb_dark));
                if front {
                    under.extend(b.layer(1, t, w, h, sb_dark))
                }
            }
        }
        under.extend(bursts);
        if let Some(b) = self.sb.as_mut().filter(|_| !front) {
            under.extend(b.layer(1, t, w, h, sb_dark))
        }
        if covered {
            under.clear()
        }
        // stable draws this layer at any darkness (black at 100 % dim, still covering what is under it)
        cv.title = under.len();
        if let Some(title) = self.title.as_ref() {
            under.extend(title.cmds(t - self.title_from, w, h, title_dark))
        }
        cv.metadata_dark = title_dark;
        for c in [cv.cursor.as_mut(), cv.hud.as_mut()].into_iter().flatten() {
            *c += under.len()
        }
        cv.under = under.len();
        cv.cmds.splice(0..0, under);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spinner_hides_the_background() {
        let bm = osm_beatmap::parse("[HitObjects]\n256,192,3000,12,0,5000\n");
        let img = Arc::new(Image {
            w: 2,
            h: 2,
            rgba: vec![255; 16],
        });
        let mut bg = PlayBg::new(Some(img), &Scene::new(&bm, 0), vec![], 20.0, false);
        let mut cv = Canvas::new(16, 9, 0);
        bg.draw(&mut cv, 3000, 0.0, &[], Some(1.0));
        assert!(cv.cmds.is_empty(), "covered: nothing under the playfield");
        // fading in on a widescreen window: the background darkens to dim + alpha·(100 − dim)
        let mut cv = Canvas::new(16, 9, 0);
        bg.draw(&mut cv, 2800, 0.0, &[], Some(0.5));
        assert!(
            matches!(&cv.cmds[0], Cmd::Sprite { tint, .. } if (tint[0] - 0.4).abs() < 1e-6),
            "drawn at 0.6 darkness"
        );
        // for that frame only: the background's own darkness isn't raised, so it doesn't ease back from black after the spinner
        assert!(bg.dark < 0.6, "got {}", bg.dark);
        // 4:3: no darkening
        let mut bg = PlayBg::new(None, &Scene::new(&bm, 0), vec![], 20.0, false);
        bg.draw(&mut Canvas::new(4, 3, 0), 2800, 0.0, &[], Some(0.5));
        assert!(bg.dark < 0.6);
    }

    #[test]
    fn dim_follows_breaks_and_kiai() {
        let bm = osm_beatmap::parse("[Difficulty]\nApproachRate:5\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n5000,-100,4,1,0,100,0,1\n[HitObjects]\n256,192,3000,1,0\n256,192,20000,1,0\n");
        let scene = Scene::new(&bm, 0);
        let img = Arc::new(Image {
            w: 2,
            h: 2,
            rgba: vec![255; 16],
        });
        let mut bg = PlayBg::new(Some(img), &scene, vec![(8000, 12000)], 80.0, false);
        let run = |bg: &mut PlayBg, t0: i32, t1: i32| {
            for t in (t0..t1).step_by(16) {
                bg.draw(&mut Canvas::new(4, 4, 0), t, t as f64, &[], None)
            }
        };
        run(&mut bg, 0, 1500);
        assert!(
            (bg.dim - 50.0).abs() < 0.5,
            "intro eases to the break level, got {}",
            bg.dim
        );
        run(&mut bg, 1500, 4900);
        assert!(
            (bg.dim - 80.0).abs() < 0.5 && (bg.dark - 0.8).abs() < 0.01,
            "play: dim level, got {} / {}",
            bg.dim,
            bg.dark
        );
        run(&mut bg, 4900, 5030);
        assert!(
            bg.dim < 70.0,
            "kiai start flashes toward the break level, got {}",
            bg.dim
        );
        run(&mut bg, 5030, 10000);
        assert!((bg.dim - 50.0).abs() < 0.5, "break, got {}", bg.dim);
        let mut cv = Canvas::new(4, 4, 0);
        bg.draw(&mut cv, 10000, 10000.0, &[], None);
        // a combo burst kicks the dim toward the break level by 0.4 of the gap
        run(&mut bg, 12100, 14000);
        let before = bg.dim;
        bg.draw(&mut Canvas::new(4, 4, 0), 14001, 14001.0, &[14001], None);
        assert!(
            (bg.dim
                - (before - ((before - 50.0) * 0.4).ceil()
                    + (80.0 - (before - ((before - 50.0) * 0.4).ceil())) / 15.0))
                .abs()
                < 0.01,
            "burst kick, got {}",
            bg.dim
        );
        assert!(matches!(&cv.cmds[0], Cmd::Sprite { tint, .. } if (tint[0] - 0.5).abs() < 0.01));
    }

    #[test]
    fn story_fire_in_front_off_puts_the_foreground_above_the_bursts() {
        let dir = crate::storyboard::tests::png_dir("fire", &["a.png"]);
        let bm = osm_beatmap::parse(
            "[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,3000,1,0\n",
        );
        let scene = Scene::new(&bm, 0);
        let burst = Arc::new(Image {
            w: 3,
            h: 3,
            rgba: vec![255; 36],
        });
        let order = |front: &str| {
            let osu = format!("[General]\nStoryFireInFront: {front}\n[Events]\nSprite,Foreground,TopLeft,\"a.png\",0,0\n F,0,0,10000,1\n");
            let mut bg = PlayBg::new(None, &scene, vec![], 0.0, false);
            bg.sb = Some(crate::storyboard::Board::new(
                osm_beatmap::storyboard::parse(&osu, None),
                &bm,
                &dir,
                None,
                None,
                false,
            ));
            let mut cv = Canvas::new(640, 480, 0);
            // the layer alpha needs a few frames to come up
            for t in 0..30 {
                cv = Canvas::new(640, 480, 0);
                cv.cmds.push(Cmd::Sprite {
                    img: burst.clone(),
                    cx: 0.0,
                    cy: 0.0,
                    w: 3.0,
                    h: 3.0,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: 1.0,
                    additive: false,
                });
                cv.bursts = 0..1;
                bg.sb.as_mut().unwrap().step(t as f64 * 16.7, &bm, &[]);
                bg.draw(&mut cv, 100 + t, t as f64 * 16.7, &[], None);
            }
            // the 1x1 storyboard sprite vs the 3x3 burst, in draw order
            cv.cmds
                .iter()
                .filter_map(|c| match c {
                    Cmd::Sprite { img, .. } => Some(img.w),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(order("1")[..2], [1, 3]);
        assert_eq!(order("0")[..2], [3, 1]);
    }

    #[test]
    fn dim_eases_per_60hz_tick_not_per_frame() {
        let bm = osm_beatmap::parse("[Difficulty]\nApproachRate:5\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,3000,1,0\n256,192,20000,1,0\n");
        let scene = Scene::new(&bm, 0);
        let mut bg = PlayBg::new(None, &scene, vec![], 80.0, false);
        // 1000 fps: the burst kick (80 -> 68) must still be there 50 ms later (3 ticks: 80 - 12·(14/15)³ ≈ 70.2)
        for t in 0..10000 {
            bg.draw(&mut Canvas::new(4, 4, 0), t, t as f64, &[], None)
        }
        for t in 10000..10050 {
            bg.draw(&mut Canvas::new(4, 4, 0), t, t as f64, &[10000], None)
        }
        assert!((69.0..72.0).contains(&bg.dim), "got {}", bg.dim);
    }

    #[test]
    fn storyboard_background_fades_out_over_250ms() {
        let osu = "[Events]\n0,0,\"bg.jpg\",0,0\nSprite,Background,Centre,\"bg.jpg\",320,240\n F,0,0,10000,1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,3000,1,0\n";
        let bm = osm_beatmap::parse(osu);
        let sb = osm_beatmap::storyboard::parse(osu, None);
        assert!(sb.replaces_bg);
        let scene = Scene::new(&bm, 0);
        let img = Arc::new(Image {
            w: 2,
            h: 2,
            rgba: vec![255; 16],
        });
        let mut bg = PlayBg::new(Some(img), &scene, vec![], 0.0, false);
        bg.sb = Some(crate::storyboard::Board::new(
            sb,
            &bm,
            std::path::Path::new("."),
            None,
            None,
            false,
        ));
        let alpha = |cv: &Canvas| {
            cv.cmds.iter().find_map(|c| match c {
                Cmd::Sprite { alpha, w, .. } if *w > 2.0 => Some(*alpha),
                _ => None,
            })
        };
        bg.loaded = false;
        let mut cv = Canvas::new(4, 4, 0);
        bg.draw(&mut cv, 0, -500.0, &[], None);
        bg.draw(&mut cv, 0, 0.0, &[], None);
        assert_eq!(alpha(&cv), Some(1.0), "still loading: no fade");
        bg.loaded = true;
        bg.draw(&mut Canvas::new(4, 4, 0), 0, 0.0, &[], None);
        let mut cv = Canvas::new(4, 4, 0);
        bg.draw(&mut cv, 125, 125.0, &[], None);
        assert!((alpha(&cv).unwrap() - 0.5).abs() < 0.01);
        let mut cv = Canvas::new(4, 4, 0);
        bg.draw(&mut cv, 250, 250.0, &[], None);
        assert_eq!(alpha(&cv), None);
    }

    #[test]
    fn storyboard_toggle_fades_its_layers_out_and_back() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../osu!(stable)/Songs/1011011 nekodex - new beginnings");
        if !dir.exists() {
            return eprintln!("skip: no install");
        }
        let osu = "[Events]\nSprite,Foreground,Centre,\"black.png\",320,240\n F,0,0,100000,1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,3000,1,0\n";
        let bm = osm_beatmap::parse(osu);
        let scene = Scene::new(&bm, 0);
        let mut bg = PlayBg::new(None, &scene, vec![], 0.0, false);
        bg.sb = Some(crate::storyboard::Board::new(
            osm_beatmap::storyboard::parse(osu, None),
            &bm,
            &dir,
            None,
            None,
            false,
        ));
        let sprites = |bg: &mut PlayBg, t: i32| {
            let b = bg.sb.as_mut().unwrap();
            b.step(t as f64, &bm, &[]);
            let mut cv = Canvas::new(64, 48, 0);
            bg.draw(&mut cv, t, t as f64, &[], None);
            cv.cmds
                .iter()
                .filter(|c| matches!(c, Cmd::Sprite { .. }))
                .count()
        };
        for t in (0..500).step_by(16) {
            sprites(&mut bg, t);
        }
        assert!(sprites(&mut bg, 500) > 0);
        // 0.07 per 60 Hz frame: gone within 15 frames of disabling, back once re-enabled
        bg.sb.as_mut().unwrap().enabled = false;
        for t in (516..800).step_by(16) {
            sprites(&mut bg, t);
        }
        assert_eq!(sprites(&mut bg, 800), 0);
        bg.sb.as_mut().unwrap().enabled = true;
        for t in (816..1100).step_by(16) {
            sprites(&mut bg, t);
        }
        assert!(sprites(&mut bg, 1100) > 0);
    }
}
