//! osmium's "Master (window inactive)" volume (cfg VolumeInactive, osu!(lazer)'s option): everything fades to that share of the volume
//! while the window is inactive, and back when it's active again. The volume settings themselves aren't touched.

/// The fade running: the window was `active` since `since` (ms), when the factor was `from`; it goes to `to`.
#[derive(Clone, Copy)]
pub struct Fade {
    active: bool,
    since: f64,
    from: f32,
    to: f32,
}

impl Default for Fade {
    fn default() -> Self {
        Self {
            active: true,
            since: f64::MIN,
            from: 1.0,
            to: 1.0,
        }
    }
}

impl Fade {
    /// The volume factor at `now` (ms); `inactive`: the option, 0..1 (read as the window goes inactive). lazer's times: 4 s down, 0.4 s up.
    pub fn update(&mut self, active: bool, inactive: f32, now: f64) -> f32 {
        if active != self.active {
            *self = Self {
                active,
                since: now,
                from: self.at(now),
                to: if active { 1.0 } else { inactive },
            }
        }
        self.at(now)
    }

    fn at(&self, now: f64) -> f32 {
        let p =
            super::nxui::out_quint((now - self.since) / if self.active { 400.0 } else { 4000.0 });
        self.from * (1.0 - p) + self.to * p
    }
}

#[test]
fn fades_down_and_back_without_a_jump() {
    let mut f = Fade::default();
    assert_eq!(f.update(true, 0.25, 0.0), 1.0);
    assert_eq!(f.update(false, 0.25, 1000.0), 1.0);
    let mid = f.update(false, 0.25, 1500.0);
    assert!(mid < 1.0 && mid > 0.25);
    assert_eq!(f.update(true, 0.25, 1500.0), mid);
    assert_eq!(f.update(true, 0.25, 1900.0), 1.0);
    f.update(false, 0.25, 2000.0);
    assert_eq!(f.update(false, 0.25, 6000.0), 0.25);
}
