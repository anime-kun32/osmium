//! Cursor sparkles (stable's Player cursor bursts): `star2` thrown from the game cursor.
//! - When: on each 60 Hz game frame while a slider / spinner is active (its span holds the song time) with Relax, Autopilot or
//!   (kiai and a game button held); every third 60 Hz frame in break mode (a break, or before / after gameplay: the lead-in too); 6 at once in the hit's combo colour when Relax /
//!   Autopilot hits a circle (5 with MyPcSucks) or a slider head. Never while paused / unpausing / failed, nor while the player
//!   hides the mouse (idle outside active play when watching, Cinema).
//! - Each: field 6 at the drawn cursor (virtual units), Centre, additive, colour StarBreakAdditive (skin.ini, default LightPink) or
//!   the combo colour; lives 300..999 ms: scale 1 → [0, 2) ([0, 1.1) with MyPcSucks) and rotation [−2, 2) → [−2, 2) rad (ease out),
//!   fade from the cursor's alpha to 0 (linear). Thrown at 4 × the cursor's movement per 60 Hz frame (units/s), plus: with Relax /
//!   Autopilot / kiai outside breaks and not sliding / spinning a random (±500, ±500); else with both buttons (±460, ±160), left
//!   (−460..0, ±40), right (0..460, ±40). Gravity 8 per 60 Hz frame (480 units/s²) on the game clock (paused too).
//! - Drawn in the Player's additive layer: over the HUD, under the overlays and the cursor; while paused at 1 − the pause screen's
//!   black alpha.
use crate::draw::Canvas;
use crate::skinned::{ease_out, sprite, Sprites};

const FRAME: f64 = 1000.0 / 60.0;

struct Spark {
    t0: f64,
    ms: f64,
    at: (f32, f32),
    v: (f32, f32),
    scale: f32,
    a0: f32,
    rot: (f32, f32),
    /// None: StarBreakAdditive
    tint: Option<(u8, u8, u8)>,
}

/// One frame's state. `cursor`: the drawn game cursor (window px) and its alpha; `buttons`: (left, right) game buttons held;
/// `sliding` / `spinning`: stable's active object; `hits`: combo colours of this frame's Relax / Autopilot circle (true) or slider
/// head (false) hits; `can_burst`: playing (not paused / unpausing / failed) and the mouse not hidden.
pub struct Frame<'a> {
    pub now: f64,
    pub cursor: (f32, f32),
    pub cursor_alpha: f32,
    pub ratio: f32,
    pub can_burst: bool,
    pub watching: bool,
    pub relax: bool,
    pub kiai: bool,
    pub in_break: bool,
    pub buttons: (bool, bool),
    pub sliding: bool,
    pub spinning: bool,
    pub hits: &'a [((u8, u8, u8), bool)],
    pub my_pc_sucks: bool,
}

pub struct Sparkles {
    list: Vec<Spark>,
    sixty_last: f64,
    break_frames: u32,
    last_pos: (f32, f32),
    velocity: (f32, f32),
    /// game-clock ms the play completed (stable's `Ruleset.OnCompletion`): the sparks then fade out over 700 ms from their alpha
    pub completed: Option<f64>,
}

impl Sparkles {
    pub fn new(now: f64) -> Self {
        Self {
            list: vec![],
            sixty_last: now,
            break_frames: 0,
            last_pos: (f32::NAN, f32::NAN),
            velocity: (0.0, 0.0),
            completed: None,
        }
    }

    /// stable's shared generator: `Next(lo, hi)`
    fn int(&mut self, lo: i32, hi: i32) -> f32 {
        osm_beatmap::random::shared().next_range(lo, hi) as f32
    }

    /// GameBase's 60 Hz frame: due once 16.67 ms passed since the last (kept on the grid unless more than 500 ms behind, outside
    /// sliders / spinners and replay mode)
    fn sixty(&mut self, now: f64, sliding: bool, spinning: bool, watching: bool) -> bool {
        if now - self.sixty_last < FRAME {
            return false;
        }
        self.sixty_last = if !sliding && !spinning && !watching && now - self.sixty_last > 500.0 {
            now - FRAME
        } else {
            self.sixty_last + FRAME
        };
        true
    }

    /// While paused: only the global 60 Hz clock runs (the Player's update is skipped), so it doesn't fall behind and fire a
    /// burst per update on resuming.
    pub fn tick(&mut self, now: f64, sliding: bool, spinning: bool, watching: bool) {
        self.sixty(now, sliding, spinning, watching);
    }

    pub fn update(&mut self, f: &Frame) {
        self.list.retain(|s| f.now - s.t0 < s.ms);
        let pos = (f.cursor.0 / f.ratio, f.cursor.1 / f.ratio);
        let sixty = self.sixty(f.now, f.sliding, f.spinning, f.watching);
        if sixty {
            if !self.last_pos.0.is_nan() {
                self.velocity = (pos.0 - self.last_pos.0, pos.1 - self.last_pos.1)
            }
            self.last_pos = pos;
        }
        if !f.can_burst {
            return;
        }
        for &(c, circle) in f.hits {
            for _ in 0..if circle && f.my_pc_sucks { 5 } else { 6 } {
                self.burst(f, pos, Some(c))
            }
        }
        if sixty && (f.relax || f.kiai && (f.buttons.0 || f.buttons.1)) && (f.sliding || f.spinning)
        {
            self.burst(f, pos, None)
        }
        if f.in_break && sixty {
            self.break_frames += 1;
            if self.break_frames > 2 {
                self.break_frames = 0;
                self.burst(f, pos, None)
            }
        }
    }

    fn burst(&mut self, f: &Frame, at: (f32, f32), tint: Option<(u8, u8, u8)>) {
        let ms = self.int(300, 1000) as f64;
        let (scale, rot) = {
            let mut rng = osm_beatmap::random::shared();
            // NextSingle(max), then the start angle in double precision, then NextSingle(-2, 2)
            let scale = rng.next_double() as f32 * if f.my_pc_sucks { 1.1 } else { 2.0 };
            (
                scale,
                (
                    (rng.next_double() * 4.0 - 2.0) as f32,
                    rng.next_single(-2.0, 2.0),
                ),
            )
        };
        let mut v = (self.velocity.0 * 4.0, self.velocity.1 * 4.0);
        if (f.relax || f.kiai) && !f.in_break {
            if !f.sliding && !f.spinning {
                v = (self.int(-500, 500), self.int(-500, 500))
            }
        } else {
            let (dx, dy) = match f.buttons {
                (true, true) => (self.int(-460, 460), self.int(-160, 160)),
                (true, false) => (self.int(-460, 0), self.int(-40, 40)),
                (false, true) => (self.int(0, 460), self.int(-40, 40)),
                _ => (0.0, 0.0),
            };
            v = (v.0 + dx, v.1 + dy);
        }
        self.list.push(Spark {
            t0: f.now,
            ms,
            at,
            v,
            scale,
            a0: f.cursor_alpha,
            rot,
            tint,
        });
    }

    /// A spark's alpha: its fade from the cursor's alpha to 0, or once the play completed (stable's `Ruleset.OnCompletion`) from its
    /// alpha then to 0 over 700 ms.
    fn alpha(&self, s: &Spark, now: f64) -> f32 {
        match self.completed {
            Some(c) if now > c && s.t0 <= c => {
                s.a0 * (1.0 - ((c - s.t0) / s.ms) as f32).max(0.0)
                    * (1.0 - ((now - c) / 700.0) as f32).max(0.0)
            }
            _ => s.a0 * (1.0 - ((now - s.t0).max(0.0) / s.ms) as f32),
        }
    }

    /// Under `cv.cursor`; `alpha`: the layer's (1, or 1 − the pause screen's black while paused).
    pub fn draw(&self, cv: &mut Canvas, sp: &Sprites, now: f64, alpha: f32) {
        let Some(star) = &sp.star2 else { return };
        let r = cv.h as f32 / 480.0;
        let base = sp
            .ini
            .colour("StarBreakAdditive")
            .unwrap_or((255, 182, 193));
        let mut out = Canvas {
            cmds: vec![],
            ..Canvas::new(0, 0, 0)
        };
        for s in &self.list {
            let el = (now - s.t0).max(0.0);
            let (k, secs) = ((el / s.ms) as f32, (el / 1000.0) as f32);
            let (x, y) = (
                s.at.0 + s.v.0 * secs,
                s.at.1 + s.v.1 * secs + 240.0 * secs * secs,
            );
            let e = ease_out(k);
            let tint = s.tint.unwrap_or(base);
            sprite(
                &mut out,
                star,
                x * r,
                y * r,
                r,
                0.625 * (1.0 + (s.scale - 1.0) * e),
                s.rot.0 + (s.rot.1 - s.rot.0) * e,
                tint,
                self.alpha(s, now) * alpha,
                true,
            );
        }
        let at = cv.cursor.unwrap_or(cv.cmds.len()).min(cv.cmds.len());
        if let Some(c) = cv.cursor.as_mut() {
            *c += out.cmds.len()
        }
        cv.cmds.splice(at..at, out.cmds);
    }
}

#[test]
fn bursts_follow_stables_triggers() {
    let f = |now: f64| Frame {
        now,
        cursor: (320.0, 240.0),
        cursor_alpha: 1.0,
        ratio: 1.0,
        can_burst: true,
        watching: false,
        relax: false,
        kiai: false,
        in_break: false,
        buttons: (false, false),
        sliding: false,
        spinning: false,
        hits: &[],
        my_pc_sucks: false,
    };
    // a break: one every third 60 Hz frame
    let mut s = Sparkles::new(0.0);
    for i in 1..=9 {
        s.update(&Frame {
            in_break: true,
            ..f(i as f64 * FRAME + 0.01)
        })
    }
    assert_eq!(s.list.len(), 3);
    // sliding: only with Relax / Autopilot or kiai + a button; every 60 Hz frame
    let mut s = Sparkles::new(0.0);
    for i in 1..=4 {
        s.update(&Frame {
            sliding: true,
            kiai: true,
            ..f(i as f64 * FRAME + 0.01)
        })
    }
    assert!(s.list.is_empty());
    for i in 5..=8 {
        s.update(&Frame {
            sliding: true,
            kiai: true,
            buttons: (true, false),
            ..f(i as f64 * FRAME + 0.01)
        })
    }
    assert_eq!(s.list.len(), 4);
    // Relax hits: 6 per circle (5 with MyPcSucks) / slider head, in the combo colour; nothing while bursts are off
    let mut s = Sparkles::new(0.0);
    s.update(&Frame {
        hits: &[((1, 2, 3), true), ((4, 5, 6), false)],
        ..f(1.0)
    });
    s.update(&Frame {
        hits: &[((1, 2, 3), true)],
        my_pc_sucks: true,
        ..f(2.0)
    });
    s.update(&Frame {
        hits: &[((1, 2, 3), true)],
        can_burst: false,
        in_break: true,
        ..f(3.0 * FRAME)
    });
    assert_eq!(
        (s.list.len(), s.list[0].tint, s.list[6].tint),
        (17, Some((1, 2, 3)), Some((4, 5, 6)))
    );
    assert!(s
        .list
        .iter()
        .all(|p| (300.0..1000.0).contains(&p.ms) && (0.0..2.0).contains(&p.scale)));
    // a pause while watching: the clock keeps up, so resuming is one 60 Hz frame, not a burst per update
    let mut s = Sparkles::new(0.0);
    for i in 1..=120 {
        s.tick(i as f64 * FRAME + 0.01, false, false, true)
    }
    for i in 0..10 {
        s.update(&Frame {
            in_break: true,
            watching: true,
            ..f(121.0 * FRAME + 0.01 + i as f64 * 0.1)
        })
    }
    assert!(s.list.len() <= 1);
}

/// Completion: a spark already out fades from its alpha then to 0 over 700 ms; one thrown later keeps its own fade.
#[test]
fn completion_fades_sparks_over_700ms() {
    let spark = |t0| Spark {
        t0,
        ms: 1000.0,
        at: (0.0, 0.0),
        v: (0.0, 0.0),
        scale: 1.0,
        a0: 1.0,
        rot: (0.0, 0.0),
        tint: None,
    };
    let mut s = Sparkles::new(0.0);
    s.completed = Some(200.0);
    assert!(
        (s.alpha(&spark(0.0), 550.0) - 0.8 * 0.5).abs() < 1e-5
            && (s.alpha(&spark(300.0), 550.0) - 0.75).abs() < 1e-5
    );
}
