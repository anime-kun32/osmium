//! Gameplay pause menu (Player toggles, keyboard). All in stable's 640x480 space
//! centred on the window (field 10), scale `0.625 / skin scale` like every UI sprite.
//! Paused: black quad (depth 0.98) fades to 0.8 (0.95 for old skins) over 300 ms, `pause-overlay` + `pause-continue` (0,-100), `pause-retry`
//! (0,10), `pause-back` (0,120) FadeIn(300). Buttons: hover Scale 1→1.1 120 ms ease out (reverse on leave), hover sound `pause-<b>-hover` else
//! `pause-hover`; a click spawns an additive copy fading out over 400 ms while scaling ×1.01. ↑/↓ shows two `arrow-pause` (else
//! `play-warningarrow`, tinted (0,114,255)) at x ∓170, scale 0.8: slide in from ∓340 over 300 ms (ease in), FadeIn 300, then bob 45 out
//! (ease out) and back (ease in), 300 ms each, looping; a selection change moves them to the button's y over 100 ms (ease out) + `pause-hover`.
//! Continue fades them out over 200 ms from where they are (still moving); a new selection after pausing again brings new ones.
//! Enter / Space activates the selection (Continue without one), Esc continues.
//! Continue: black + overlay FadeOut(800), buttons FadeOut(300); then the orange `cursor` (scale 1.2, at the mouse position of the pause) has to
//! be clicked (radius 1.2·20/2 units, only once the black quad's fade ended) to resume, with a copy pulsing Scale 1.2→3 / Fade 1→0 over 1000 ms
//! (additive, looping) and the `unpause` banner at the centre. Hover tints the cursor Orange→White over 200 ms. No cursor (play resumes when
//! the fade ends) during a break or outside the gameplay span, in the lead-in, in replays and with Relax / Autopilot.
//! Fail menu (with the failed flag): same black quad and Retry / Back, no overlay and no Continue; `fail-background`
//! (depth 0.985, between the quad and the buttons) scaled to the full height (768 / its height) fades in over 600 ms. ↓ first selects Retry and the
//! arrows only toggle Retry / Back; Enter without a selection does nothing; Esc goes back to song select (no click sound).
//! The fail menu also shows "Press F1 to view replay\nPress F2 to save replay" (text 16, bold, shadowed, white, at (10, 10)); F1 watches the
//! failed play as a replay, F2 exports its .osr to Replays/ (both in osmium `game`). osmium adds "Press F3 to render replay" (its video
//! export of the failed play; off with LEGACY=1).
//! Replay mode (watching / Auto): no menu; the black quad fades 0 → 0.5 over 500 ms and the built-in `menu-osu` cookie (Centre, scale
//! 0.6, (100,100,100)) fades in over 500; resuming fades them out (800 / 300) with no cursor; Esc leaves to song select.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{ease_out, Sp};
use osm_assets::SkinLookup;
use std::sync::Arc;

const BUTTON_Y: [f32; 3] = [-100.0, 10.0, 120.0];
const ORANGE: [f32; 3] = [1.0, 165.0 / 255.0, 0.0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    None,
    Continue,
    Retry,
    Back,
    Resume,
    /// Esc while waiting for the resume click: paused again
    Pause,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Hidden,
    Paused,
    Resuming,
}

pub struct Pause {
    overlay: Option<Sp>,
    fail_bg: Option<Sp>,
    buttons: [Option<Sp>; 3],
    arrow: Option<(Sp, [f32; 3])>,
    cursor: Option<Sp>,
    unpause: Option<Sp>,
    state: State,
    failed: bool,
    /// ms the state began; black quad, overlay and button alphas when it did (stable's fades start from the current value, so a quick
    /// Esc Esc turns a half-done fade around)
    since: f64,
    bg_from: f32,
    ov_from: f32,
    btn_from: f32,
    /// black quad target: 0.8, 0.95 for old (Version 1) skins
    dim: f32,
    /// per button: (hovered, since)
    hover: [(bool, f64); 3],
    /// keyboard selection: (button, previous y, change time); arrows appeared at `arrows_at`
    sel: Option<(usize, f32, f64)>,
    arrows_at: f64,
    /// arrows left over from a Continue, fading out over 200 ms from their alpha then (their motion goes on): (selection, `arrows_at`,
    /// alpha, time)
    arrows_out: Option<((usize, f32, f64), f64, f32, f64)>,
    /// click copies: (button, scale at the click, time)
    flashes: Vec<(usize, f32, f64)>,
    /// resume cursor in window px, its hover (hovered, since)
    at: (f32, f32),
    cur_hover: (bool, f64),
    /// resume without the cursor click (break / before gameplay, lead-in, replays, Relax / Autopilot)
    instant: bool,
    /// the fail menu's replay hint (text, bold font) and its lines rendered for a window height
    hint: Option<(String, fontdue::Font)>,
    hint_lines: std::cell::RefCell<Option<(usize, Vec<Arc<osm_assets::Image>>, f32)>>,
    /// replay mode's pause screen, and its cookie
    pub replay: bool,
    cookie: Option<Sp>,
    /// Window focus (stable, once the pause screen exists): Retry / Back stop taking the mouse and fade to dark grey while the window is
    /// away, and come back 500 ms after it returns. (built, locked, pending re-enable times, tint (from, to, start))
    built: bool,
    locked: bool,
    unlocks: Vec<f64>,
    tint: (f32, f32, f64),
}

/// Retry / Back's tint while the window is away (`Color.DarkGray`)
const AWAY_GREY: f32 = 169.0 / 255.0;

/// Arrow y (480 space, centre-relative) for a keyboard selection.
fn arrow_y(sel: Option<(usize, f32, f64)>, now: f64) -> f32 {
    let Some((i, from, t)) = sel else { return 0.0 };
    if from.is_nan() {
        BUTTON_Y[i]
    } else {
        from + (BUTTON_Y[i] - from) * ease_out(prog(now, t, 100.0))
    }
}

/// Whether this frame's window focus reaches the play (it pauses, or the pause menu's Retry / Back lock or unlock). `playing`: in active
/// play, not watching, in a break or in a match. The menu only hears a change; an active play is asked again every frame it is away.
pub fn focus_event(focused: bool, changed: bool, playing: bool, menu: bool) -> bool {
    if menu {
        changed
    } else {
        playing && (changed || !focused)
    }
}

fn ease_in(x: f32) -> f32 {
    x.clamp(0.0, 1.0).powi(2)
}
fn prog(now: f64, t0: f64, ms: f64) -> f32 {
    ((now - t0) / ms).clamp(0.0, 1.0) as f32
}

impl Pause {
    pub fn new(skin: &SkinLookup) -> Self {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let arrow = get("arrow-pause")
            .map(|s| (s, [1.0; 3]))
            .or_else(|| get("play-warningarrow").map(|s| (s, [0.0, 114.0 / 255.0, 1.0])));
        // the resume cursor is always the built-in one (flag 1 = built-in resources), never the skin's
        let cursor = skin
            .find_in("cursor", osm_assets::Source::Builtin)
            .map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            });
        Self {
            overlay: get("pause-overlay"),
            fail_bg: get("fail-background"),
            failed: false,
            buttons: [get("pause-continue"), get("pause-retry"), get("pause-back")],
            arrow,
            cursor,
            unpause: get("unpause"),
            state: State::Hidden,
            since: f64::MIN,
            bg_from: 0.0,
            ov_from: 0.0,
            btn_from: 0.0,
            dim: if osm_assets::skin::SkinIni::load(skin.skin_dir.as_deref()).new_style() {
                0.8
            } else {
                0.95
            },
            hover: [(false, f64::MIN); 3],
            sel: None,
            arrows_at: 0.0,
            arrows_out: None,
            flashes: vec![],
            at: (0.0, 0.0),
            cur_hover: (false, f64::MIN),
            instant: false,
            hint: None,
            hint_lines: Default::default(),
            replay: false,
            cookie: skin
                .find_in("menu-osu", osm_assets::Source::Builtin)
                .map(|f| Sp {
                    img: Arc::new(f.img),
                    scale: f.scale,
                }),
            built: false,
            locked: false,
            unlocks: vec![],
            tint: (1.0, 1.0, f64::MIN),
        }
    }

    fn away_tint(&self, now: f64) -> f32 {
        let (a, b, t) = self.tint;
        a + (b - a) * prog(now, t, 100.0)
    }
    fn fade_tint(&mut self, to: f32, now: f64) {
        self.tint = (self.away_tint(now), to, now)
    }

    /// The window gained or lost focus. Nothing before the first pause; pausing again re-enables the buttons but keeps their tint.
    pub fn window_active(&mut self, active: bool, now: f64) {
        if !self.built {
            return;
        }
        // (a scheduled re-enable is not cancelled by losing focus again)
        if active {
            self.unlocks.push(now + 500.0)
        } else {
            self.locked = true;
            self.fade_tint(AWAY_GREY, now)
        }
    }
    fn run_unlocks(&mut self, now: f64) {
        let due: Vec<f64> = self.unlocks.iter().copied().filter(|&t| t <= now).collect();
        self.unlocks.retain(|&t| t > now);
        for t in due {
            self.locked = false;
            self.fade_tint(1.0, t)
        }
    }
    /// Retry / Back take the mouse
    fn usable(&self, i: usize) -> bool {
        i == 0 || !self.locked
    }

    /// The play unpauses from outside the menu (replay mode's comment box); false when it wasn't paused.
    pub fn unpause(&mut self, now: f64) -> bool {
        if self.state != State::Paused || self.failed {
            return false;
        }
        self.resume(now);
        true
    }

    fn replay_screen(&self) -> bool {
        self.replay && !self.failed
    }

    /// The game is frozen (paused or waiting for the resume click).
    pub fn active(&self) -> bool {
        self.state != State::Hidden
    }
    /// The pause / fail menu is up (stable's; false while waiting for the resume click).
    pub fn menu(&self) -> bool {
        self.state == State::Paused
    }
    /// Hovering the resume cursor (stable's tooltip: Player_ClickToResume), once the pause screen's 800 ms fade-out is over: like the click
    /// so the tooltip never shows over the fading menu.
    pub fn resume_hovered(&self, now: f64) -> bool {
        self.state == State::Resuming
            && !self.instant
            && self.cur_hover.0
            && now - self.since >= 800.0
    }

    /// the black quad's alpha (0 when hidden)
    pub fn bg_alpha(&self, now: f64) -> f32 {
        match self.state {
            State::Hidden => 0.0,
            // replay mode's fade starts from 0 each time
            State::Paused if self.replay_screen() => 0.5 * prog(now, self.since, 500.0),
            State::Paused => {
                self.bg_from + (self.dim - self.bg_from) * prog(now, self.since, 300.0)
            }
            State::Resuming => self.bg_from * (1.0 - prog(now, self.since, 800.0)),
        }
    }

    /// The overlay's and the buttons' alphas: FadeIn(300) while paused, FadeOut(800) / FadeOut(300) while resuming, each from where it was.
    fn layer_alpha(&self, now: f64) -> (f32, f32) {
        match self.state {
            State::Hidden => (0.0, 0.0),
            State::Paused if self.replay_screen() => {
                let k = prog(now, self.since, 500.0);
                (self.ov_from + (1.0 - self.ov_from) * k, 0.0)
            }
            State::Resuming if self.replay_screen() => {
                (self.ov_from * (1.0 - prog(now, self.since, 300.0)), 0.0)
            }
            State::Paused => {
                let k = prog(now, self.since, 300.0);
                (
                    self.ov_from + (1.0 - self.ov_from) * k,
                    self.btn_from + (1.0 - self.btn_from) * k,
                )
            }
            State::Resuming => (
                self.ov_from * (1.0 - prog(now, self.since, 800.0)),
                self.btn_from * (1.0 - prog(now, self.since, 300.0)),
            ),
        }
    }

    /// Pause at `now`; `mouse`: window px, clamped into the window, where the resume cursor will be.
    pub fn pause(&mut self, now: f64, mouse: (f32, f32), (w, h): (usize, usize)) {
        if self.state == State::Hidden {
            self.at = (
                mouse.0.clamp(1.0, w as f32 - 1.0),
                mouse.1.clamp(1.0, h as f32 - 1.0),
            )
        }
        self.bg_from = self.bg_alpha(now);
        (self.ov_from, self.btn_from) = self.layer_alpha(now);
        (self.state, self.since, self.sel) = (State::Paused, now, None);
        self.hover = [(false, f64::MIN); 3];
        (self.built, self.locked) = (true, false);
    }

    /// The fail menu at `now` (once the fail animation ended). `view_replay`: the localised "Press F1 to view replay";
    /// `builtin`: where the bold text face comes from.
    pub fn fail(&mut self, now: f64, view_replay: &str, builtin: &[&osm_assets::Resources]) {
        self.failed = true;
        self.hint = builtin
            .iter()
            .find_map(|r| r.bytes("Aller_Bd"))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
            // (osmium's own third line: F3 renders the play to a video)
            .map(|f| {
                (
                    format!(
                        "{view_replay}\nPress F2 to save replay{}",
                        if crate::extras::enabled() {
                            "\nPress F3 to render replay"
                        } else {
                            ""
                        }
                    ),
                    f,
                )
            });
        self.bg_from = self.bg_alpha(now);
        (self.ov_from, self.btn_from) = self.layer_alpha(now);
        (self.state, self.since, self.sel) = (State::Paused, now, None);
        self.hover = [(false, f64::MIN); 3];
        (self.built, self.locked) = (true, false);
    }

    fn button_scale(&self, i: usize, now: f64) -> f32 {
        let (h, t) = self.hover[i];
        let k = ease_out(prog(now, t, 120.0)) * 0.1;
        if h {
            1.0 + k
        } else if t == f64::MIN {
            1.0
        } else {
            1.1 - k
        }
    }

    /// Centre (window px) and size of button `i` at scale `s`.
    fn button_rect(
        &self,
        i: usize,
        (w, h): (usize, usize),
        s: f32,
    ) -> Option<(f32, f32, f32, f32)> {
        let b = self.buttons[i].as_ref()?;
        let k = h as f32 / 480.0 * 0.625 / b.scale as f32 * s;
        Some((
            w as f32 / 2.0,
            h as f32 / 2.0 + BUTTON_Y[i] * h as f32 / 480.0,
            b.img.w as f32 * k,
            b.img.h as f32 * k,
        ))
    }

    fn activate(
        &mut self,
        i: usize,
        now: f64,
        sounds: &mut Vec<&'static [&'static str]>,
    ) -> Action {
        self.flashes.push((i, self.button_scale(i, now), now));
        match i {
            0 => {
                sounds.push(&["pause-continue-click"]);
                self.resume(now);
                Action::Continue
            }
            1 => {
                sounds.push(&["pause-retry-click"]);
                Action::Retry
            }
            _ => {
                sounds.push(&["pause-back-click"]);
                Action::Back
            }
        }
    }

    /// Hover on / off for button `i`, rebased so its scale continues from where it is.
    fn set_hover(&mut self, i: usize, on: bool, now: f64) {
        let s = self.button_scale(i, now);
        let p = if on { (s - 1.0) / 0.1 } else { (1.1 - s) / 0.1 };
        let back = 120.0 * (1.0 - (1.0 - p.clamp(0.0, 1.0)).sqrt()) as f64;
        self.hover[i] = (on, now - back);
    }

    fn resume(&mut self, now: f64) {
        // the buttons stop taking input, so a hovered one loses its hover and shrinks back while the click copy stays
        // enlarged: Continue's click leaves a ghost
        for i in 0..3 {
            if self.hover[i].0 {
                self.set_hover(i, false, now)
            }
        }
        if let Some(sel) = self.sel {
            self.arrows_out = Some((sel, self.arrows_at, prog(now, self.arrows_at, 300.0), now))
        }
        self.bg_from = self.bg_alpha(now);
        (self.ov_from, self.btn_from) = self.layer_alpha(now);
        (self.state, self.since, self.sel) = (State::Resuming, now, None);
        self.cur_hover = (false, f64::MIN);
    }

    /// One frame. `click`: a mouse button / game key went down this frame; `keys`: 'u' 'd' (arrows), '\n' (Enter / Space), '\x1b' (Esc).
    /// `input`: false while the screen fades out after Retry / Back. `instant` (read while paused): Continue needs no cursor click (it still
    /// waits for the 800 ms fade-out). Sounds: each entry plays its first sample found.
    pub fn update(
        &mut self,
        now: f64,
        mouse: (f32, f32),
        click: bool,
        keys: &[char],
        size: (usize, usize),
        input: bool,
        instant: bool,
    ) -> (Vec<&'static [&'static str]>, Action) {
        let mut sounds = vec![];
        self.run_unlocks(now);
        if self.state == State::Paused {
            self.instant = instant || self.replay_screen()
        }
        self.flashes.retain(|f| now - f.2 < 400.0);
        match self.state {
            State::Hidden => (sounds, Action::None),
            State::Paused if self.replay_screen() => (
                sounds,
                if input && keys.contains(&'\x1b') {
                    Action::Back
                } else {
                    Action::None
                },
            ),
            State::Paused => {
                // without input (fading out after Retry / Back) nothing checks the hover, so a clicked button stays enlarged and its
                // click copy only lights it up
                for i in (self.failed as usize..3).filter(|_| input) {
                    let hov = self.usable(i)
                        && self
                            .button_rect(i, size, self.button_scale(i, now))
                            .is_some_and(|(x, y, bw, bh)| {
                                (mouse.0 - x).abs() < bw / 2.0 && (mouse.1 - y).abs() < bh / 2.0
                            });
                    if hov != self.hover[i].0 {
                        self.set_hover(i, hov, now);
                        if hov && crate::window_active() {
                            sounds.push(
                                [
                                    &["pause-continue-hover", "pause-hover"][..],
                                    &["pause-retry-hover", "pause-hover"],
                                    &["pause-back-hover", "pause-hover"],
                                ][i],
                            )
                        }
                    }
                }
                if !input {
                    return (sounds, Action::None);
                }
                if click {
                    if let Some(i) = (0..3).find(|&i| self.hover[i].0) {
                        crate::click::landed();
                        let a = self.activate(i, now, &mut sounds);
                        return (sounds, a);
                    }
                }
                for &k in keys {
                    match k {
                        '\x1b' if self.failed => return (sounds, Action::Back),
                        '\x1b' => {
                            self.resume(now);
                            return (sounds, Action::Continue);
                        }
                        '\n' => {
                            return match self.sel {
                                Some((i, ..)) => {
                                    let a = self.activate(i, now, &mut sounds);
                                    (sounds, a)
                                }
                                None if self.failed => (sounds, Action::None),
                                None => {
                                    self.resume(now);
                                    (sounds, Action::Continue)
                                }
                            }
                        }
                        'u' | 'd' => {
                            let d = if k == 'u' { -1 } else { 1 };
                            match self.sel {
                                None => {
                                    self.sel = Some((
                                        if d < 0 { 2 } else { self.failed as usize },
                                        f32::NAN,
                                        now,
                                    ));
                                    self.arrows_at = now
                                }
                                Some((i, ..)) => {
                                    sounds.push(&["pause-hover"]);
                                    let y = arrow_y(self.sel, now);
                                    let i = i as i32;
                                    self.sel = Some((
                                        if self.failed {
                                            (i + d + 1) % 2 + 1
                                        } else {
                                            (i + d + 3) % 3
                                        } as usize,
                                        y,
                                        now,
                                    ));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                (sounds, Action::None)
            }
            State::Resuming => {
                let r = 1.2 * 20.0 * size.1 as f32 / 480.0 / 2.0;
                let hov = (mouse.0 - self.at.0).powi(2) + (mouse.1 - self.at.1).powi(2) < r * r;
                if hov != self.cur_hover.0 {
                    self.cur_hover = (hov, now)
                }
                if keys.contains(&'\x1b') {
                    self.pause(now, mouse, size);
                    return (sounds, Action::Pause);
                }
                // (the resume cursor is a clickable sprite)
                if input && hov && click {
                    crate::click::landed()
                }
                if (self.instant || input && hov && click) && now - self.since >= 800.0 {
                    self.state = State::Hidden;
                    return (sounds, Action::Resume);
                }
                (sounds, Action::None)
            }
        }
    }

    pub fn draw(&self, cv: &mut Canvas, now: f64) {
        if self.state == State::Hidden {
            return;
        }
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let quad = |cv: &mut Canvas,
                    s: &Sp,
                    cx: f32,
                    cy: f32,
                    sc: f32,
                    tint: [f32; 3],
                    alpha: f32,
                    additive: bool,
                    flip: bool| {
            if alpha <= 0.0 {
                return;
            }
            let k = r * 0.625 / s.scale as f32 * sc;
            cv.cmds.push(Cmd::Sprite {
                img: s.img.clone(),
                cx,
                cy,
                w: s.img.w as f32 * k,
                h: s.img.h as f32 * k,
                ang: 0.0,
                uv: if flip {
                    [1.0, 0.0, 0.0, 1.0]
                } else {
                    [0.0, 0.0, 1.0, 1.0]
                },
                tint,
                alpha,
                additive,
            });
        };
        // `unpause` (depth 0.9), the cursor (0.99) and its pulse (1) are in the playfield-layer sprite manager,
        // drawn under the whole pause screen: they show through as the black quad and buttons fade
        if self.state == State::Resuming && !self.instant {
            if let Some(u) = &self.unpause {
                quad(cv, u, w / 2.0, h / 2.0, 1.0, [1.0; 3], 1.0, false, false)
            }
            if let Some(c) = &self.cursor {
                let k = prog(now, self.cur_hover.1, 200.0);
                let k = if self.cur_hover.0 {
                    k
                } else if self.cur_hover.1 == f64::MIN {
                    0.0
                } else {
                    1.0 - k
                };
                quad(
                    cv,
                    c,
                    self.at.0,
                    self.at.1,
                    1.2,
                    std::array::from_fn(|i| ORANGE[i] + (1.0 - ORANGE[i]) * k),
                    1.0,
                    false,
                    false,
                );
                let p = (((now - self.since) % 1000.0) / 1000.0) as f32;
                quad(
                    cv,
                    c,
                    self.at.0,
                    self.at.1,
                    1.2 + 1.8 * p,
                    ORANGE,
                    1.0 - ease_out(p),
                    true,
                    false,
                );
            }
        }
        cv.rect(0.0, 0.0, w, h, [0.0; 3], self.bg_alpha(now), false);
        let (ov, ba) = self.layer_alpha(now);
        if self.replay_screen() {
            if let Some(c) = &self.cookie {
                quad(
                    cv,
                    c,
                    w / 2.0,
                    h / 2.0,
                    0.6,
                    [100.0 / 255.0; 3],
                    ov,
                    false,
                    false,
                )
            }
            return;
        }
        if self.failed {
            if let Some(b) = &self.fail_bg {
                quad(
                    cv,
                    b,
                    w / 2.0,
                    h / 2.0,
                    768.0 * b.scale as f32 / b.img.h as f32,
                    [1.0; 3],
                    prog(now, self.since, 600.0),
                    false,
                    false,
                )
            }
        } else if let Some(o) = &self.overlay {
            quad(cv, o, w / 2.0, h / 2.0, 1.0, [1.0; 3], ov, false, false)
        }
        for i in self.failed as usize..3 {
            let Some(b) = &self.buttons[i] else { continue };
            let tint = if i == 0 { 1.0 } else { self.away_tint(now) };
            quad(
                cv,
                b,
                w / 2.0,
                h / 2.0 + BUTTON_Y[i] * r,
                self.button_scale(i, now),
                [tint; 3],
                ba,
                false,
                false,
            );
        }
        for &(i, s, t) in &self.flashes {
            let Some(b) = &self.buttons[i] else { continue };
            let p = prog(now, t, 400.0);
            quad(
                cv,
                b,
                w / 2.0,
                h / 2.0 + BUTTON_Y[i] * r,
                s * (1.0 + 0.01 * p),
                [1.0; 3],
                1.0 - p,
                true,
                false,
            );
        }
        if let Some((a, tint)) = &self.arrow {
            let arrows = |cv: &mut Canvas, sel: (usize, f32, f64), at: f64, al: f32| {
                let dt = now - at;
                // slide in from 170 further out (∓340) over 300, then 45 out (ease out) and back (ease in), 300 ms each
                let off = if dt < 300.0 {
                    170.0 * (1.0 - ease_in(prog(now, at, 300.0)))
                } else {
                    let c = (dt - 300.0) % 600.0;
                    45.0 * if c < 300.0 {
                        ease_out((c / 300.0) as f32)
                    } else {
                        1.0 - ease_in(((c - 300.0) / 300.0) as f32)
                    }
                };
                let y = h / 2.0 + arrow_y(Some(sel), now) * r;
                quad(
                    cv,
                    a,
                    w / 2.0 + (-170.0 - off) * r,
                    y,
                    0.8,
                    *tint,
                    al,
                    false,
                    false,
                );
                quad(
                    cv,
                    a,
                    w / 2.0 + (170.0 + off) * r,
                    y,
                    0.8,
                    *tint,
                    al,
                    false,
                    true,
                );
            };
            if let Some((sel, at, a0, t)) = self.arrows_out {
                arrows(cv, sel, at, a0 * (1.0 - prog(now, t, 200.0)))
            }
            if let Some(sel) = self.sel.filter(|_| self.state == State::Paused) {
                arrows(cv, sel, self.arrows_at, prog(now, self.arrows_at, 300.0))
            }
        }
        // the replay hint: 16 pt text (× H/768 pt, ×96/72 px), its shadow two black copies at alpha 100/255 offset (∓d, +d), d = clamp(pt/14, 0.5, 1)
        if let Some((text, font)) = self
            .hint
            .as_ref()
            .filter(|_| self.failed && self.state == State::Paused)
        {
            let pt = 16.0 * h / 768.0;
            let px = pt * 96.0 / 72.0;
            let mut cache = self.hint_lines.borrow_mut();
            if cache.as_ref().is_none_or(|c| c.0 != cv.h) {
                let lines = text
                    .split('\n')
                    .filter_map(|l| crate::select::text_image(font, l, px).map(Arc::new))
                    .collect();
                *cache = Some((
                    cv.h,
                    lines,
                    font.horizontal_line_metrics(px)
                        .map_or(px * 1.2, |m| m.new_line_size),
                ));
            }
            let (_, lines, step) = cache.as_ref().unwrap();
            let d = (pt / 14.0).clamp(0.5, 1.0);
            for (i, img) in lines.iter().enumerate() {
                let (x, y) = (10.0 * r, 10.0 * r + i as f32 * step);
                let (iw, ih) = (img.w as f32, img.h as f32);
                for (dx, dy, tint, a) in [
                    (-d, d, [0.0; 3], 100.0 / 255.0),
                    (d, d, [0.0; 3], 100.0 / 255.0),
                    (0.0, 0.0, [1.0; 3], 1.0),
                ] {
                    cv.cmds.push(Cmd::Sprite {
                        img: img.clone(),
                        cx: x + dx + iw / 2.0,
                        cy: y + dy + ih / 2.0,
                        w: iw,
                        h: ih,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint,
                        alpha: a,
                        additive: false,
                    });
                }
            }
        }
    }

    /// The fail menu is up (F1 views the replay).
    pub fn failed_menu(&self) -> bool {
        self.failed && self.state == State::Paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare() -> Pause {
        Pause {
            overlay: None,
            fail_bg: None,
            failed: false,
            buttons: [None, None, None],
            arrow: None,
            cursor: None,
            unpause: None,
            state: State::Hidden,
            since: f64::MIN,
            bg_from: 0.0,
            ov_from: 0.0,
            btn_from: 0.0,
            dim: 0.8,
            hover: [(false, f64::MIN); 3],
            sel: None,
            arrows_at: 0.0,
            arrows_out: None,
            flashes: vec![],
            at: (0.0, 0.0),
            cur_hover: (false, f64::MIN),
            instant: false,
            hint: None,
            hint_lines: Default::default(),
            replay: false,
            cookie: None,
            built: false,
            locked: false,
            unlocks: vec![],
            tint: (1.0, 1.0, f64::MIN),
        }
    }

    #[test]
    fn replay_pause_has_no_menu() {
        let (mut p, size) = (bare(), (640, 480));
        p.replay = true;
        p.pause(0.0, (10.0, 10.0), size);
        assert_eq!(p.bg_alpha(250.0), 0.25);
        assert_eq!(
            p.update(300.0, (320.0, 140.0), true, &['\n'], size, true, false)
                .1,
            Action::None
        );
        assert!(p.unpause(1000.0));
        assert_eq!(
            p.update(1500.0, (0.0, 0.0), false, &[], size, true, false)
                .1,
            Action::None
        );
        assert_eq!(
            p.update(1800.0, (0.0, 0.0), false, &[], size, true, false)
                .1,
            Action::Resume
        );
        p.pause(2000.0, (10.0, 10.0), size);
        assert_eq!(
            p.update(2100.0, (0.0, 0.0), false, &['\x1b'], size, true, false)
                .1,
            Action::Back
        );
    }

    #[test]
    fn keyboard_and_resume_flow() {
        let (mut p, size) = (bare(), (640, 480));
        p.pause(0.0, (100.0, 100.0), size);
        // first ↑ selects Back (no sound), then ↓ wraps to Continue, ↓ Retry; Enter activates it
        assert!(p
            .update(10.0, (0.0, 0.0), false, &['u'], size, true, false)
            .0
            .is_empty());
        p.update(20.0, (0.0, 0.0), false, &['d'], size, true, false);
        p.update(30.0, (0.0, 0.0), false, &['d'], size, true, false);
        assert_eq!(
            p.update(40.0, (0.0, 0.0), false, &['\n'], size, true, false)
                .1,
            Action::Retry
        );
        // Esc continues; the resume click needs the cursor and the 800 ms fade
        assert_eq!(
            p.update(50.0, (0.0, 0.0), false, &['\x1b'], size, true, false)
                .1,
            Action::Continue
        );
        assert_eq!(
            p.update(100.0, (100.0, 100.0), true, &[], size, true, false)
                .1,
            Action::None
        );
        assert_eq!(
            p.update(900.0, (300.0, 300.0), true, &[], size, true, false)
                .1,
            Action::None
        );
        assert_eq!(
            p.update(900.0, (105.0, 100.0), true, &[], size, true, false)
                .1,
            Action::Resume
        );
        assert!(!p.active());
    }

    #[test]
    fn quick_esc_esc_fades_from_where_it_was() {
        let (mut p, size) = (bare(), (640, 480));
        p.pause(0.0, (100.0, 100.0), size);
        p.update(150.0, (0.0, 0.0), false, &['\x1b'], size, true, false);
        // half faded in: the fade-outs start at 0.5 (not 1), and pausing again fades in from there
        let (ov, ba) = p.layer_alpha(150.0);
        assert!(
            (ov - 0.5).abs() < 1e-6
                && (ba - 0.5).abs() < 1e-6
                && (p.bg_alpha(150.0) - 0.4).abs() < 1e-6
        );
        assert!((p.layer_alpha(300.0).1 - 0.25).abs() < 1e-6);
        p.update(300.0, (0.0, 0.0), false, &['\x1b'], size, true, false);
        assert!(
            (p.layer_alpha(300.0).1 - 0.25).abs() < 1e-6
                && (p.layer_alpha(375.0).1 - 0.4375).abs() < 1e-6
        );
    }

    #[test]
    fn only_continue_drops_the_hover_for_a_ghost() {
        let (mut p, size) = (bare(), (640, 480));
        p.pause(0.0, (100.0, 100.0), size);
        // Retry / Back: the screen fades out without input, the hovered button keeps its 1.1 scale under its click copy
        p.hover[1] = (true, 0.0);
        p.update(500.0, (0.0, 0.0), false, &[], size, false, false);
        assert!(p.hover[1].0 && p.button_scale(1, 500.0) == 1.1);
        // Continue: the hover goes, the button shrinks back from 1.1 while the copy stays enlarged
        p.hover[0] = (true, 0.0);
        p.resume(600.0);
        assert!(!p.hover[0].0 && p.button_scale(0, 600.0) == 1.1);
        assert!(p.button_scale(0, 720.0) == 1.0);
    }

    #[test]
    fn continue_fades_the_arrows_from_where_they_were() {
        let (mut p, size) = (bare(), (640, 480));
        p.pause(0.0, (100.0, 100.0), size);
        p.update(100.0, (0.0, 0.0), false, &['d'], size, true, false);
        p.update(250.0, (0.0, 0.0), false, &['\x1b'], size, true, false);
        // 150 ms into their 300 ms fade-in: they fade out from 0.5, keeping the selection they had
        let (sel, _, a0, t) = p.arrows_out.unwrap();
        assert!(sel.0 == 0 && (a0 - 0.5).abs() < 1e-6 && t == 250.0 && p.sel.is_none());
    }

    #[test]
    fn instant_resume_skips_the_cursor() {
        let (mut p, size) = (bare(), (640, 480));
        p.pause(0.0, (100.0, 100.0), size);
        assert_eq!(
            p.update(10.0, (0.0, 0.0), false, &['\x1b'], size, true, true)
                .1,
            Action::Continue
        );
        assert_eq!(
            p.update(500.0, (0.0, 0.0), false, &[], size, true, false).1,
            Action::None
        );
        assert!(!p.resume_hovered(500.0));
        assert_eq!(
            p.update(810.0, (0.0, 0.0), false, &[], size, true, false).1,
            Action::Resume
        );
    }

    #[test]
    fn fail_menu_has_no_continue() {
        let (mut p, size) = (bare(), (640, 480));
        p.fail(0.0, "Press F1 to view replay", &[]);
        // Enter without a selection does nothing; ↓ selects Retry, ↓ / ↑ toggle Retry and Back
        assert_eq!(
            p.update(10.0, (0.0, 0.0), false, &['\n'], size, true, false)
                .1,
            Action::None
        );
        p.update(20.0, (0.0, 0.0), false, &['d'], size, true, false);
        assert_eq!(p.sel.unwrap().0, 1);
        p.update(30.0, (0.0, 0.0), false, &['d'], size, true, false);
        assert_eq!(p.sel.unwrap().0, 2);
        p.update(40.0, (0.0, 0.0), false, &['u'], size, true, false);
        assert_eq!(p.sel.unwrap().0, 1);
        assert_eq!(
            p.update(50.0, (0.0, 0.0), false, &['\n'], size, true, false)
                .1,
            Action::Retry
        );
        assert_eq!(
            p.update(60.0, (0.0, 0.0), false, &['\x1b'], size, true, false)
                .1,
            Action::Back
        );
    }

    #[test]
    fn active_play_is_asked_to_pause_every_frame_away() {
        assert!(focus_event(false, true, true, false));
        assert!(
            focus_event(false, false, true, false),
            "a break ended while away"
        );
        assert!(!focus_event(false, true, false, false) && !focus_event(true, false, true, false));
        assert!(focus_event(true, true, false, true) && !focus_event(false, false, false, true));
    }

    #[test]
    fn away_window_locks_retry_and_back_until_500ms_after_return() {
        let (mut p, size) = (bare(), (640, 480));
        p.window_active(false, 0.0);
        assert!(!p.locked, "no pause screen yet");
        p.pause(0.0, (10.0, 10.0), size);
        p.window_active(false, 100.0);
        assert!(p.locked && p.usable(0) && !p.usable(1) && !p.usable(2));
        p.window_active(true, 200.0);
        p.update(699.0, (0.0, 0.0), false, &[], size, true, false);
        assert!(p.locked);
        p.update(700.0, (0.0, 0.0), false, &[], size, true, false);
        assert!(!p.locked && (p.away_tint(800.0) - 1.0).abs() < 1e-6);
    }
}
