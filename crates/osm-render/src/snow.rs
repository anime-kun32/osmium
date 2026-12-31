//! Menu snow (cfg MenuSnow, stable's snow visualisation on the main menu): flakes fall from above the screen, drift with the mouse, and
//! pile up on the flakes that landed before them. All in virtual units (480 high, the window's width / ratio wide).
use crate::draw::Canvas;
use crate::skinned::{sprite, Sp};

/// One flake. `drift` / `wobble` are stable's integer tags: the sideways speed (× 1/5000 units per 60 fps frame) and what gets added to
/// it each frame; a landed flake has both at 0 and fades out over 60 s from its alpha.
#[derive(Clone, Debug)]
struct Flake {
    x: f32,
    y: f32,
    alpha: f32,
    scale: f32,
    rot: f32,
    drift: i32,
    wobble: i32,
    landed: Option<f64>,
}

#[derive(Default)]
pub struct Snow {
    flakes: Vec<Flake>,
    /// the height snow has piled up to, per whole virtual x (0: none); the screen's width + 1 columns, fixed at the first update (stable:
    /// when the menu is made)
    piles: Vec<f32>,
    mouse_last: (f32, f32),
}

/// One update's input: the 60 Hz tick (stable spawns and drifts only then), frame ratio, the snow option, the music's level words per
/// side as BASS reports them / 32768 (a channel that isn't playing fails the query: 0xFFFF each), kiai, the mouse (virtual) and the
/// screen size (virtual).
pub struct SnowIn {
    pub tick: bool,
    pub frame_ratio: f32,
    pub on: bool,
    pub levels: (f32, f32),
    pub kiai: bool,
    pub mouse: (f32, f32),
    pub size: (f32, f32),
}

impl Snow {
    /// `flake_h`: the flake texture's height in texture px (logical); `now`: game ms (for the landed fades).
    pub fn update(&mut self, i: &SnowIn, flake_h: f32, now: f64) {
        let (w, h) = i.size;
        if self.piles.is_empty() {
            self.piles = vec![0.0; w as usize + 1]
        }
        let piles_n = self.piles.len();
        if i.tick {
            if !self.flakes.is_empty() {
                // the mouse's horizontal movement pushes the falling flakes
                if self.mouse_last != (0.0, 0.0) && self.mouse_last != i.mouse {
                    let push = ((i.mouse.0 - self.mouse_last.0) * 10.0) as i32;
                    for f in self.flakes.iter_mut().filter(|f| f.landed.is_none()) {
                        f.drift += push
                    }
                }
                self.mouse_last = i.mouse;
                for p in self.piles.iter_mut().filter(|p| **p > 0.0 && **p < h) {
                    *p += 0.05
                }
            }
            if i.on {
                let (l, r) = (i.levels.0 * 32768.0, i.levels.1 * 32768.0);
                let chance = if i.kiai {
                    0.5
                } else {
                    ((l + r - 30000.0) / 35536.0).clamp(0.1, 0.5) * 0.4
                };
                let mut rng = osm_beatmap::random::shared();
                if rng.next_double() > (1.0 - chance) as f64 {
                    let x = rng.next_single(0.0, w);
                    let alpha = rng.next_single(0.0, 0.7);
                    let scale = rng.next_single(0.1, 0.6);
                    let drift = rng.next_range(-500, 500);
                    let wobble = rng.next_range(-2, 2);
                    self.flakes.push(Flake {
                        x,
                        y: -50.0,
                        alpha,
                        scale,
                        rot: 0.0,
                        drift,
                        wobble,
                        landed: None,
                    });
                }
            }
        }
        let piles = &mut self.piles;
        for f in self.flakes.iter_mut().filter(|f| f.landed.is_none()) {
            let inside = f.x >= 0.0 && f.x < w;
            let col = (f.x.max(0.0) as usize).min(piles_n - 1);
            let pile = if inside { piles[col] } else { 0.0 };
            let bottom = f.y + f.scale * (flake_h / 1.6 / 2.0);
            if bottom >= h || (pile > 0.0 && pile <= bottom) {
                (f.drift, f.wobble, f.landed) = (0, 0, Some(now));
                if !inside {
                    continue;
                }
                piles[col] = f.y + f.scale * (flake_h / 1.6 / 4.0);
            }
            // (a flake that spawned with neither speed nor wobble hangs where it is)
            if f.drift != 0 || f.wobble != 0 {
                f.drift += f.wobble;
                f.x += f.drift as f32 / 5000.0 * i.frame_ratio;
                f.y += i.frame_ratio;
                f.rot += f.drift as f32 / 10000.0 * i.frame_ratio * 0.4;
            }
        }
        self.flakes
            .retain(|f| f.landed.is_none_or(|t| now - t < 60000.0));
    }

    /// Flakes as additive sprites, centred, at their scale (texture px × 0.625 virtual units).
    pub(crate) fn draw(&self, cv: &mut Canvas, flake: &Sp, ratio: f32, now: f64) {
        for f in &self.flakes {
            let a = f.landed.map_or(f.alpha, |t| {
                f.alpha * (1.0 - ((now - t) / 60000.0) as f32).max(0.0)
            });
            sprite(
                cv,
                flake,
                f.x * ratio,
                f.y * ratio,
                ratio,
                0.625 * f.scale,
                f.rot,
                (255, 255, 255),
                a,
                true,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(on: bool) -> SnowIn {
        SnowIn {
            tick: true,
            frame_ratio: 1.0,
            on,
            levels: (0.0, 0.0),
            kiai: true,
            mouse: (0.0, 0.0),
            size: (640.0, 480.0),
        }
    }

    #[test]
    fn flakes_fall_land_and_pile() {
        let mut s = Snow::default();
        for k in 0..2000 {
            s.update(&input(true), 32.0, k as f64 * 16.0)
        }
        assert!(!s.flakes.is_empty());
        // flakes that landed in view left a pile there; none of them move any more
        assert!(s.piles.iter().any(|&p| p > 0.0));
        let landed: Vec<_> = s
            .flakes
            .iter()
            .filter(|f| f.landed.is_some())
            .cloned()
            .collect();
        assert!(!landed.is_empty());
        s.update(&input(false), 32.0, 40000.0);
        // each of them is still where it landed (looked up by landing time and place: a flake landing in this update can sit before them
        // in the list, so their order says nothing)
        for l in &landed {
            assert!(
                s.flakes
                    .iter()
                    .any(|f| f.landed == l.landed && f.x == l.x && f.y == l.y),
                "{l:?} moved"
            )
        }
        // a minute later they are gone (only flakes landing in that very update are left)
        s.update(&input(false), 32.0, 200000.0);
        assert!(s
            .flakes
            .iter()
            .all(|f| f.landed.is_none_or(|t| t == 200000.0)));
    }
}
