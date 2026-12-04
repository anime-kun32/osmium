//! The Flashlight mod's overlay (stable's ruleset flashlight layer): the built-in `flashlightv2` texture (black, a soft hole in the middle)
//! centred on the cursor, which it follows with a 120 ms ease-out step every frame, its scale (the hole's size) easing 0.1 per 60 Hz frame
//! toward 3.2 (combo < 100), 2.6 (< 200), 2 (200+) or 8 in breaks; while a slider is being held a black full-window quad at 0.8 dims the rest.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{sprite, Sp};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flashlight {
    /// centre in window px
    pub pos: (f32, f32),
    pub scale: f32,
    /// the slider dimming quad's alpha (0 or 0.8)
    pub lights_out: f32,
    /// window size the position is in
    pub size: (f32, f32),
}

impl Flashlight {
    /// Created at the play's load: at the top-left corner, scale 1 (it opens up to its target over the first frames).
    pub fn new(size: (f32, f32)) -> Self { Self { pos: (0.0, 0.0), scale: 1.0, lights_out: 0.0, size } }

    /// One update, `elapsed` game ms after the previous one. `cursor` in window px. While paused only the position follows.
    pub fn step(&mut self, elapsed: f64, cursor: (f32, f32), combo: i32, in_break: bool, sliding: bool, paused: bool) {
        let (w, h) = self.size;
        let r = h / 480.0;
        let off = (w - 640.0 * r) / 2.0;
        // the target is clamped to the 4:3 area; the step is stable's tween at `elapsed` of 120 ms (unclamped: a long frame overshoots back)
        let target = (cursor.0.clamp(off, off + 640.0 * r), cursor.1.clamp(0.0, 480.0 * r));
        let x = (elapsed / 120.0) as f32;
        if x != 0.0 {
            let k = if x == 1.0 { 1.0 } else { -x * (x - 2.0) };
            self.pos = (self.pos.0 + (target.0 - self.pos.0) * k, self.pos.1 + (target.1 - self.pos.1) * k);
        }
        if paused { return }
        self.lights_out = if sliding { 0.8 } else { 0.0 };
        let goal = if in_break { 8.0 } else if combo < 100 { 3.2 } else if combo < 200 { 2.6 } else { 2.0 };
        let d = (0.1 * elapsed / (1000.0 / 60.0)) as f32;
        self.scale = if self.scale > goal { (self.scale - d).max(goal) } else { (self.scale + d).min(goal) };
    }

    /// One catch update: the light sits on the catcher (window px), its scale easing toward 5.2 (combo < 100), 4.6 (< 200), 4 (200+) or 8 in
    /// breaks; nothing dims the rest.
    pub fn step_catch(&mut self, elapsed: f64, catcher: (f32, f32), combo: i32, in_break: bool, paused: bool) {
        self.pos = catcher;
        if paused { return }
        self.lights_out = 0.0;
        let goal = if in_break { 8.0 } else if combo < 100 { 5.2 } else if combo < 200 { 4.6 } else { 4.0 };
        let d = (0.1 * elapsed / (1000.0 / 60.0)) as f32;
        self.scale = if self.scale > goal { (self.scale - d).max(goal) } else { (self.scale + d).min(goal) };
    }

    /// `bypassed`: its mod icon clicked off while watching: the light at 0.4 alpha, the slider dimming at 120/255 of its own.
    pub(crate) fn draw(&self, cv: &mut Canvas, img: &Sp, bypassed: bool) {
        let r = self.size.1 / 480.0;
        if self.lights_out > 0.0 {
            let (w, h) = self.size;
            cv.cmds.push(Cmd::Tris { pts: vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, 0.0), (w, h), (0.0, h)], rgb: [0.0; 3], alpha: self.lights_out * if bypassed { 120.0 / 255.0 } else { 1.0 }, additive: false });
        }
        sprite(cv, img, self.pos.0, self.pos.1, r, self.scale, 0.0, (0, 0, 0), if bypassed { 0.4 } else { 1.0 }, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_cursor_and_sizes_by_combo() {
        let mut f = Flashlight::new((640.0, 480.0));
        f.step(60.0, (320.0, 240.0), 0, false, false, false);
        // half of 120 ms: ease-out 0.75 of the way
        assert_eq!(f.pos, (240.0, 180.0));
        assert!((f.scale - 1.36).abs() < 1e-4);
        for _ in 0..100 { f.step(1000.0 / 60.0, (320.0, 240.0), 150, false, true, false) }
        assert!((f.scale - 2.6).abs() < 1e-6 && f.lights_out == 0.8);
        for _ in 0..100 { f.step(1000.0 / 60.0, (900.0, 240.0), 150, true, false, false) }
        assert!((f.scale - 8.0).abs() < 1e-6 && (f.pos.0 - 640.0).abs() < 1e-3);
    }
}
