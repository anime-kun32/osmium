//! Intro skip (Player): lead-in, skip button, the skip itself and hiding the button.
//! `play-skip` field 8, BottomRight at (0, 480) = the bottom-right corner, colour alpha 153 (multiplies the fade). Fades in over 400 ms;
//! hover Fade current → 1, unhover current → 0.6 (300 ms each, so after the first unhover it draws at 0.36); fades out over 200 ms once the
//! song reaches the skip point. A click (or the Skip binding) skips after a random 0..300 ms delay: `menuhit`, the button
//! vanishes and the song seeks to the skip point + rand(−80, 90).
//! With a countdown the skip ends 6 countdown beats before its "go" (`countdown`).
//! Before the audio start (lead-ins under 10 s) with a skip point past 6 s the first skip only seeks to 0 and the button stays.
//! `play-skip-{n}` frames animate from the fade-in (skin AnimationFramerate, else one pass per second). Outro skip: once the map is
//! passed with more than 3 s of storyboard left, the button fades back in over 300 ms and a skip goes to the results (`reopen`).
use crate::draw::{Canvas, Cmd};
use crate::skinned::Sp;
use osm_beatmap::Beatmap;

/// Song time the play starts at: −max(AudioLeadIn, −storyboard earliest command (≤ 0), max(1800, preempt) − first object)
/// (mania: 1800, not the preempt).
pub fn song_start(bm: &Beatmap, preempt: i32, sb_earliest: i32) -> i32 {
    song_start_in(
        bm,
        preempt,
        sb_earliest,
        bm.general.get("Mode").is_some_and(|m| m.trim() == "3"),
    )
}

/// `song_start` for a play in osu!mania (`mania`, converts included), which leads in 1800 ms whatever the preempt.
pub fn song_start_in(bm: &Beatmap, preempt: i32, sb_earliest: i32, mania: bool) -> i32 {
    let lead_in = bm
        .general
        .get("AudioLeadIn")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
        .max(-sb_earliest);
    let pre = if mania { 1800 } else { preempt.max(1800) };
    -lead_in.max(pre - bm.hit_objects.first().map_or(0, |o| o.time))
}

/// Skip point, if the intro is long enough to offer one: 6 countdown beats before "go" when a countdown plays, else first object − 8 beats
/// (beat < 500 ms) or 4 beats of the first timing point (first object − 2000 if it has no positive beat length), shown when it lies more
/// than 1200 + preempt after min(0, start).
pub fn target(bm: &Beatmap, start: i32, preempt: i32) -> Option<i32> {
    let first = bm.hit_objects.first()?.time;
    let bl = bm.timing_points.first().map_or(0.0, |p| p.beat_length);
    let t = if let Some(c) = crate::countdown::Countdown::new(bm) {
        c.skip_boundary()
    } else if bl > 0.0 {
        (first as f64 - bl * if bl < 500.0 { 8.0 } else { 4.0 }) as i32
    } else {
        first - 2000
    };
    (t - start.min(0) > 1200 + preempt).then_some(t)
}

/// Linear fade: (from, to, start, ms).
type Tween = (f32, f32, f64, f64);
fn at((a, b, t0, d): Tween, now: f64) -> f32 {
    a + (b - a) * ((now - t0) / d).clamp(0.0, 1.0) as f32
}

/// The skin's `play-skip` animation frames.
pub struct Frames(Vec<Sp>);
pub fn load_frames(skin: &osm_assets::SkinLookup) -> Frames {
    Frames(
        skin.frames("play-skip", true)
            .into_iter()
            .map(|f| Sp {
                img: std::sync::Arc::new(f.img),
                scale: f.scale,
            })
            .collect(),
    )
}

pub struct Skip {
    frames: Vec<Sp>,
    /// ms per frame and the animation's start (wall ms)
    delay: f64,
    anim_start: f64,
    pub target: i32,
    fade: Tween,
    hovered: bool,
    active: bool,
    pending: Option<f64>,
}

impl Skip {
    /// Without its frames yet (`set_frames`): a long skin animation takes a while to decode, so the caller loads it off its thread.
    pub fn new(target: i32, now: f64) -> Self {
        Self::with(vec![], target, now)
    }
    /// `framerate`: the skin's AnimationFramerate.
    pub fn set_frames(&mut self, frames: Frames, framerate: Option<i32>) {
        self.delay = 1000.0
            / framerate
                .filter(|&f| f > 0)
                .map_or(frames.0.len().max(1) as f64, |f| f as f64);
        self.frames = frames.0;
    }
    fn with(frames: Vec<Sp>, target: i32, now: f64) -> Self {
        Self {
            frames,
            delay: 1000.0,
            anim_start: now,
            target,
            fade: (0.0, 1.0, now, 400.0),
            hovered: false,
            active: true,
            pending: None,
        }
    }

    /// The outro skip: the button fades back in over 300 ms and takes clicks again (until used).
    pub fn reopen(&mut self, now: f64) {
        (self.active, self.hovered, self.pending, self.target) = (true, false, None, i32::MAX);
        self.tween(1.0, 300.0, now);
    }

    fn sp(&self, now: f64) -> Option<&Sp> {
        let n = self.frames.len();
        (n > 0).then(|| &self.frames[((now - self.anim_start).max(0.0) / self.delay) as usize % n])
    }

    fn rect(&self, (w, h): (usize, usize)) -> Option<(f32, f32, f32, f32)> {
        let s = self.frames.first()?;
        let k = h as f32 / 480.0 * 0.625 / s.scale as f32;
        let (sw, sh) = (s.img.w as f32 * k, s.img.h as f32 * k);
        Some((w as f32 - sw, h as f32 - sh, sw, sh))
    }

    /// Paused or resuming at song time `t` before the skip point: stable sets the button's alpha to (1 − the pause screen's black layer
    /// alpha) × 0.6 every update, so it dims as the pause screen comes up and is left at 0.6 after a resume; its frames keep animating.
    /// (Not for the outro skip, `target` = MAX: that is past stable's skip point.)
    pub fn pause_dim(&mut self, t: i32, black: f32, now: f64) {
        if t < self.target && self.target != i32::MAX {
            let a = (1.0 - black) * 0.6;
            self.fade = (a, a, now, 1.0)
        }
    }

    /// The mouse is on the button.
    pub fn hovered(&self) -> bool {
        self.active && self.hovered
    }

    fn tween(&mut self, to: f32, ms: f64, now: f64) {
        self.fade = (at(self.fade, now), to, now, ms)
    }

    /// One frame at song time `t`. `click`: a button went down; `key`: the Skip binding; `delay`: the random 0..300 ms for a new request;
    /// `double`: this skip only goes to the audio start, so the button stays for a second one.
    /// True = skip now (the caller seeks to `target` + jitter, or 0, and plays `menuhit`).
    pub fn update(
        &mut self,
        now: f64,
        t: i32,
        mouse: (f32, f32),
        click: bool,
        key: bool,
        size: (usize, usize),
        delay: f64,
        double: bool,
    ) -> bool {
        if !self.active {
            return false;
        }
        let hov = self.rect(size).is_some_and(|(x, y, w, h)| {
            mouse.0 >= x && mouse.0 < x + w && mouse.1 >= y && mouse.1 < y + h
        });
        if hov != self.hovered {
            self.hovered = hov;
            self.tween(if hov { 1.0 } else { 0.6 }, 300.0, now)
        }
        if click && hov {
            crate::click::landed()
        }
        if (click && hov || key) && self.pending.is_none() {
            self.pending = Some(now + delay)
        }
        if t >= self.target {
            self.active = false;
            self.tween(0.0, 200.0, now);
            return false;
        }
        if self.pending.is_some_and(|p| now >= p) {
            self.pending = None;
            if !double {
                (self.active, self.fade) = (false, (0.0, 0.0, now, 1.0))
            }
            return true;
        }
        false
    }

    /// Inserted before the cursor (`cv.cursor`), as the button sits in the play sprite manager.
    pub fn draw(&self, cv: &mut Canvas, now: f64) {
        let (Some(s), Some((x, y, w, h))) = (self.sp(now), self.rect((cv.w, cv.h))) else {
            return;
        };
        let alpha = at(self.fade, now) * 153.0 / 255.0;
        if alpha <= 0.0 {
            return;
        }
        let at = cv.cursor.unwrap_or(cv.cmds.len());
        cv.cmds.insert(
            at,
            Cmd::Sprite {
                img: s.img.clone(),
                cx: x + w / 2.0,
                cy: y + h / 2.0,
                w,
                h,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha,
                additive: false,
            },
        );
        if let Some(c) = cv.cursor.as_mut() {
            *c += 1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(lead_in: &str, first: i32, bl: f64) -> Beatmap {
        osm_beatmap::parse(&format!("osu file format v14\n[General]\nAudioLeadIn: {lead_in}\nCountdown: 0\n[TimingPoints]\n0,{bl},4,1,0,100,1,0\n[HitObjects]\n256,192,{first},1,0\n"))
    }

    #[test]
    fn pause_dims_before_the_skip_point() {
        let mut s = Skip::new(5000, 0.0);
        s.pause_dim(1000, 0.8, 500.0);
        assert!((at(s.fade, 900.0) - 0.2 * 0.6).abs() < 1e-6);
        s.pause_dim(1000, 0.0, 1000.0); // resumed: left at 0.6
        assert!((at(s.fade, 2000.0) - 0.6).abs() < 1e-6);
        s.pause_dim(6000, 0.8, 3000.0); // past the skip point: untouched
        assert!((at(s.fade, 3000.0) - 0.6).abs() < 1e-6);
        s.reopen(4000.0);
        s.pause_dim(7000, 0.8, 4400.0); // outro skip: untouched
        assert_eq!(at(s.fade, 4400.0), 1.0);
    }

    #[test]
    fn start_and_target() {
        // short intro: no skip, start at first − 1800
        let m = map("0", 1000, 400.0);
        assert_eq!(song_start(&m, 1200, 0), -800);
        assert_eq!(target(&m, -800, 1200), None);
        // 20 s intro, beat 400 ms: 8 beats before the first object
        let m = map("0", 20000, 400.0);
        assert_eq!(song_start(&m, 1200, 0), 0);
        assert_eq!(target(&m, 0, 1200), Some(16800));
        // beat ≥ 500: 4 beats; 1000 ms after the start is too short, but a 2000 ms lead-in makes it long enough
        assert_eq!(target(&map("0", 3000, 500.0), 0, 1200), None);
        let m = map("2000", 3000, 500.0);
        assert_eq!(song_start(&m, 1200, 0), -2000);
        assert_eq!(
            song_start(&m, 1200, -4500),
            -4500,
            "a storyboard starting earlier leads in to it"
        );
        assert_eq!(target(&m, -2000, 1200), Some(1000));
        // with the default countdown the skip ends 6 countdown beats before "go"
        let m = osm_beatmap::parse("osu file format v14\n[TimingPoints]\n0,400,4,1,0,100,1,0\n[HitObjects]\n256,192,20000,1,0\n");
        assert_eq!(
            target(&m, 0, 1200),
            Some(
                crate::countdown::Countdown::new(&m)
                    .unwrap()
                    .skip_boundary()
            )
        );
    }

    #[test]
    fn click_delays_then_skips_once() {
        let mut s = Skip::with(vec![], 5000, 0.0);
        assert!(!s.update(10.0, 0, (0.0, 0.0), false, true, (640, 480), 200.0, false));
        assert!(!s.update(100.0, 100, (0.0, 0.0), false, true, (640, 480), 0.0, false));
        assert!(s.update(210.0, 210, (0.0, 0.0), false, false, (640, 480), 0.0, false));
        assert!(!s.update(220.0, 220, (0.0, 0.0), false, true, (640, 480), 0.0, false));
        // reaching the skip point hides it without skipping
        let mut s = Skip::with(vec![], 5000, 0.0);
        assert!(!s.update(10.0, 5000, (0.0, 0.0), false, true, (640, 480), 0.0, false));
        assert!(!s.update(20.0, 100, (0.0, 0.0), false, false, (640, 480), 0.0, false));
        // a double skip leaves the button for a second one
        let mut s = Skip::with(vec![], 8000, 0.0);
        assert!(s.update(10.0, -3000, (0.0, 0.0), false, true, (640, 480), 0.0, true));
        assert!(s.update(20.0, 0, (0.0, 0.0), false, true, (640, 480), 0.0, false));
        assert!(!s.update(30.0, 10, (0.0, 0.0), false, true, (640, 480), 0.0, false));
    }

    #[test]
    fn installed_maps() {
        let songs =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
        if !songs.exists() {
            return eprintln!("skip: no install");
        }
        let mut n = 0;
        for d in std::fs::read_dir(songs).unwrap().flatten() {
            for f in std::fs::read_dir(d.path())
                .unwrap()
                .flatten()
                .filter(|f| f.path().extension().is_some_and(|e| e == "osu"))
            {
                let bm =
                    osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(f.path()).unwrap()));
                let Some(first) = bm.hit_objects.first().map(|o| o.time) else {
                    continue;
                };
                let pre = first
                    - osm_beatmap::judge::Session::new(&bm, 0, Default::default()).t_start
                    - 1;
                let st = song_start(&bm, pre, 0);
                if let Some(t) = target(&bm, st, pre) {
                    n += 1;
                    eprintln!(
                        "{:>6} {:>6} {:>6} {}",
                        st,
                        t,
                        first,
                        f.file_name().to_string_lossy()
                    )
                }
            }
        }
        assert!(n > 0);
    }
}
