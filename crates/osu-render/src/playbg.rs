//! The beatmap background during play and its dim. Stable's storyboard update eases a
//! dim percentage each frame by 1/15 of the gap toward `DimLevel` (cfg, default 80), or toward `DimLevel − 30` (min 0; plain `DimLevel`
//! with cfg IHateHavingFun) while "breaking": before first object − preempt, after last object end + the 50 window, inside a `[Events]`
//! break. Kiai start drops it to the break level at once (a flash), eased back.
//! The background manager's brightness = 1 − dim/100; its darkness eases to 1 − brightness by Δ·min(1, frame ratio)·0.1 a frame
//! (0.1 while playing), starting from song select's 0.4, and the sprite is drawn at colour·(1 − darkness),
//! not at all from 0.99. Cover-scaled like song select's.
//! Also draws `crate::title` right above the background, with the same darkness (stable's layer).
//! A combo burst with a dim level below 100 drops it by ceil((dim − break level)·k), k = 0.8 with the ComboBurst option, else 0.4.
//! Not ported: video (its alpha scales the brightness), storyboards, break letterbox bars, pass-fail-layer lightening, Cinema's dim 0.
use crate::draw::{Canvas, Cmd};
use crate::Scene;
use osu_assets::Image;
use std::sync::Arc;

pub struct PlayBg {
    img: Option<Arc<Image>>,
    level: f32,
    break_level: f32,
    /// breaking before this / after `outro`; `[Events]` breaks
    intro: i32, outro: i32, breaks: Vec<(i32, i32)>,
    kiai_starts: Vec<i32>,
    /// storyboard dim (percent), background darkness, last song time / wall ms
    dim: f32, dark: f32, last: Option<(i32, f64)>,
    /// the start-of-play song title (`crate::title`), drawn in a layer sharing this darkness
    pub title: Option<crate::title::SongTitle>,
    /// combo-burst kick factor (0.8 with the ComboBurst option, else 0.4)
    pub burst_k: f32,
}

impl PlayBg {
    pub fn new(img: Option<Arc<Image>>, scene: &Scene, breaks: Vec<(i32, i32)>, dim_level: f64, i_hate_fun: bool) -> Self {
        let has_objs = !scene.objs.is_empty();
        let mut bg = Self { img, level: 0.0, break_level: 0.0,
            intro: if has_objs { scene.span.0 - scene.preempt } else { i32::MAX }, outro: if has_objs { scene.span.1 + scene.windows.2 } else { i32::MAX },
            breaks, kiai_starts: scene.kiai.iter().map(|k| k.0).collect(), dim: 0.0, dark: 0.4, last: None, title: None, burst_k: 0.4 };
        bg.set_level(dim_level, i_hate_fun);
        bg
    }

    /// The dim level (percent; stable's int), also live from the Visual Settings slider.
    pub fn set_level(&mut self, dim_level: f64, i_hate_fun: bool) {
        self.level = dim_level.clamp(0.0, 100.0).trunc() as f32;
        self.break_level = if i_hate_fun { self.level } else { (self.level - 30.0).max(0.0) };
    }

    fn breaking(&self, t: i32) -> bool { t <= self.intro || t > self.outro || self.breaks.iter().any(|b| (b.0..=b.1).contains(&t)) }

    /// One frame at song time `t`, wall ms `now`: steps the dim and puts the background under everything already in `cv`. `bursts`: combo-burst times.
    pub fn draw(&mut self, cv: &mut Canvas, t: i32, now: f64, bursts: &[i32]) {
        let (lt, lnow) = self.last.unwrap_or((t, now));
        if self.kiai_starts.iter().any(|&k| lt < k && k <= t) { self.dim -= (self.dim - self.break_level).ceil() }
        if self.level != 100.0 && bursts.iter().any(|&b| lt < b && b <= t) { self.dim -= ((self.dim - self.break_level) * self.burst_k).ceil() }
        let brk = self.breaking(t);
        // above the dim level it eases down to it even in a break
        let target = if brk && self.dim <= self.level + f32::EPSILON { self.break_level } else { self.level };
        self.dim += (target - self.dim) / 15.0;
        let want = self.dim / 100.0;
        let d = want - self.dark;
        self.dark = if d.abs() > 0.001 { self.dark + d * ((now - lnow) / (1000.0 / 60.0)).clamp(0.0, 1.0) as f32 * 0.1 } else { want };
        self.last = Some((t, now));
        if self.dark >= 0.99 { return }
        let (w, h) = (cv.w as f32, cv.h as f32);
        let mut under = vec![];
        if let Some(img) = self.img.clone() {
            let s = (w / img.w as f32).max(h / img.h as f32);
            under.push(Cmd::Sprite { cx: w / 2.0, cy: h / 2.0, w: img.w as f32 * s, h: img.h as f32 * s, img, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0 - self.dark; 3], alpha: 1.0, additive: false });
        }
        if let Some(title) = &self.title { under.extend(title.cmds(t, w, h, self.dark)) }
        if let Some(c) = cv.cursor.as_mut() { *c += under.len() }
        cv.under = under.len();
        cv.cmds.splice(0..0, under);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dim_follows_breaks_and_kiai() {
        let bm = osu_beatmap::parse("[Difficulty]\nApproachRate:5\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n5000,-100,4,1,0,100,0,1\n[HitObjects]\n256,192,3000,1,0\n256,192,20000,1,0\n");
        let scene = Scene::new(&bm, 0);
        let img = Arc::new(Image { w: 2, h: 2, rgba: vec![255; 16] });
        let mut bg = PlayBg::new(Some(img), &scene, vec![(8000, 12000)], 80.0, false);
        let run = |bg: &mut PlayBg, t0: i32, t1: i32| { for t in (t0..t1).step_by(16) { bg.draw(&mut Canvas::new(4, 4, 0), t, t as f64, &[]) } };
        run(&mut bg, 0, 1500);
        assert!((bg.dim - 50.0).abs() < 0.5, "intro eases to the break level, got {}", bg.dim);
        run(&mut bg, 1500, 4900);
        assert!((bg.dim - 80.0).abs() < 0.5 && (bg.dark - 0.8).abs() < 0.01, "play: dim level, got {} / {}", bg.dim, bg.dark);
        run(&mut bg, 4900, 5030);
        assert!(bg.dim < 70.0, "kiai start flashes toward the break level, got {}", bg.dim);
        run(&mut bg, 5030, 10000);
        assert!((bg.dim - 50.0).abs() < 0.5, "break, got {}", bg.dim);
        let mut cv = Canvas::new(4, 4, 0);
        bg.draw(&mut cv, 10000, 10000.0, &[]);
        // a combo burst kicks the dim toward the break level by 0.4 of the gap
        run(&mut bg, 12100, 14000);
        let before = bg.dim;
        bg.draw(&mut Canvas::new(4, 4, 0), 14001, 14001.0, &[14001]);
        assert!((bg.dim - (before - ((before - 50.0) * 0.4).ceil() + (80.0 - (before - ((before - 50.0) * 0.4).ceil())) / 15.0)).abs() < 0.01, "burst kick, got {}", bg.dim);
        assert!(matches!(&cv.cmds[0], Cmd::Sprite { tint, .. } if (tint[0] - 0.5).abs() < 0.01));
    }
}
