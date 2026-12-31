//! What stable's Player watches during an osu! play for score submission: whether input came in at all, the touch-screen tapping
//! pattern (jumps onto a circle tapped at once: more than 10 adds the TouchDevice mod) and the aim-assist pattern (the cursor
//! snapping onto a circle's centre), which sends a fail time of −1.

/// One play's flags. Times are the game clock (wall ms), positions osu! pixels.
#[derive(Default)]
pub struct PlayFlags {
    /// a key press once loaded, or a game click on a circle (stable's `inputReceivedAtLeastOnce`)
    pub input_seen: bool,
    /// the aim-assist pattern was seen
    pub aim_assist: bool,
    jump_count: u32,
    jump_frame: bool,
    last_press: f64,
    last_mp: Option<(f32, f32)>,
    two_ago: Option<(f32, f32)>,
    distance: f32,
    last_distance: f32,
    last_time: f64,
    two_frame_time: f64,
    hovered: (f32, f32),
    circle_present: bool,
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

impl PlayFlags {
    /// A keyboard key went down once the map loaded.
    pub fn key_pressed(&mut self) {
        self.input_seen = true
    }

    /// A game click (left / right, either key) landed on a hittable object.
    pub fn circle_clicked(&mut self, now: f64) {
        self.input_seen = true;
        self.last_press = now
    }

    /// The cursor's update (stable's `UpdateFlags`, osu! mode): `hovered` = the hittable object under it (its end position for a
    /// slider), `important` = this update's replay frame carries important data, `paused_play` = break or spinner.
    pub fn update(
        &mut self,
        now: f64,
        mp: (f32, f32),
        hovered: Option<(f32, f32)>,
        important: bool,
        in_break: bool,
        spinning: bool,
    ) {
        if self.last_mp == Some(mp) {
            return;
        }
        self.circle_present = hovered.is_some();
        if let Some(h) = hovered {
            self.hovered = h
        }
        self.distance = self.last_mp.map_or(0.0, |l| dist(mp, l));
        // touch devices: a jump of over 100 onto a circle, then the next move under 10 within 74 ms of a click on it
        if !in_break && !spinning {
            if self.jump_frame {
                if self.distance < 10.0 && now - self.last_press < 74.0 {
                    self.jump_count += 1
                }
                self.jump_frame = false;
            }
            if self.distance > 100.0 && self.circle_present {
                self.jump_frame = true
            }
        } else {
            self.jump_frame = false;
        }
        if important {
            self.check_aim_assist(now, mp, in_break, spinning)
        }
        self.two_frame_time = self.last_time;
        self.last_time = now;
        self.two_ago = self.last_mp;
        self.last_mp = Some(mp);
        self.last_distance = self.distance;
    }

    fn check_aim_assist(&mut self, now: f64, mp: (f32, f32), in_break: bool, spinning: bool) {
        let (Some(last), Some(two)) = (self.last_mp, self.two_ago) else {
            return;
        };
        let d = self.distance;
        if in_break
            || spinning
            || d <= 20.0
            || d >= 100.0
            || (d - self.last_distance).abs() >= 10.0
            || now - self.two_frame_time >= 35.0
        {
            return;
        }
        let deg = |a: (f32, f32), b: (f32, f32)| {
            ((a.1 - b.1) as f64)
                .atan2((a.0 - b.0) as f64)
                .to_degrees()
                .abs()
        };
        let reversed = (deg(last, mp) - deg(two, last)).abs() > 160.0;
        // (stable's second distance test can never pass: only "within 2 of the circle" counts)
        if (reversed || dist(mp, two) < 5.0) && dist(last, self.hovered) < 2.0 {
            self.aim_assist = true
        }
    }

    /// stable adds TouchDevice to the submitted mods past 10 detected taps.
    pub fn touch_device(&self) -> bool {
        self.jump_count > 10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taps_after_jumps_flag_a_touch_device() {
        let mut f = PlayFlags::default();
        let mut now = 0.0;
        for i in 0..12 {
            let far = if i % 2 == 0 { (0.0, 0.0) } else { (300.0, 0.0) };
            let near = (far.0 + 1.0, 0.0);
            now += 16.0;
            f.update(now, far, Some(far), false, false, false);
            f.circle_clicked(now);
            now += 16.0;
            f.update(now, near, None, false, false, false);
        }
        assert!(f.touch_device() && f.input_seen && !f.aim_assist);
    }

    #[test]
    fn snapping_back_onto_a_circle_is_aim_assist() {
        let mut f = PlayFlags::default();
        // steady 50 px moves, the middle point exactly on the hovered circle, then straight back
        f.update(0.0, (0.0, 0.0), None, true, false, false);
        f.update(10.0, (50.0, 0.0), Some((50.0, 0.0)), true, false, false);
        f.update(20.0, (0.0, 0.0), None, true, false, false);
        assert!(f.aim_assist);
    }
}
