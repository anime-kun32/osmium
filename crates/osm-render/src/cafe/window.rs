//! The Wii U build's window (same API as the desktop `window`): the game drawn at 1280x720 by GX2 (`cafe::gl`) onto the TV and the
//! GamePad, and the controllers as the mouse and keyboard stable expects. GamePad: touch = the cursor + left button, the left stick moves
//! the cursor, A / B = left / right button, ZL / L = Z and ZR / R = X (stable's default keys), X = Enter, Y = Space, + = Escape, − = F1,
//! the d-pad = the arrows, the right stick = the wheel. A Wii Remote points the cursor (A / B = the buttons, 1 / 2 = Z / X); a Pro or
//! Classic Controller works like the GamePad without touch. HOME and the system's foreground changes go through ProcUI. A press on a
//! text box brings up the system's keyboard (`cafe::keyboard`), as a tap does in the browser build.
use crate::{cafe::{gl::{self as glow, HasContext}, keyboard::{Keyboard, Outcome}}, draw::Canvas, gpu::Gpu, text_edit::{Edit, TextBox}};
use cafe_sys::{padscore::{kpad, wpad}, proc_ui, vpad};
use osm_assets::Resources;
use std::{collections::HashSet, time::{Duration, Instant}};

macro_rules! keys { ($($k:ident)*) => {
    /// Physical keys by their position (the names of winit's `KeyCode`).
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub enum KeyCode { $($k),* }
} }
keys!(KeyA KeyB KeyC KeyD KeyE KeyF KeyG KeyH KeyI KeyJ KeyK KeyL KeyM KeyN KeyO KeyP KeyQ KeyR KeyS KeyT KeyU KeyV KeyW KeyX KeyY KeyZ
    Digit0 Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Numpad0 Numpad1 Numpad2 Numpad3 Numpad4 Numpad5 Numpad6 Numpad7 Numpad8 Numpad9
    F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 F13 F14 F15 F16 F17 F18 F19 F20 F21 F22 F23 F24
    Escape Space Enter NumpadEnter Tab Backspace ArrowLeft ArrowRight ArrowUp ArrowDown Insert Delete Home End PageUp PageDown CapsLock NumLock ScrollLock
    PrintScreen Pause ShiftLeft ShiftRight ControlLeft ControlRight AltLeft AltRight SuperLeft SuperRight ContextMenu
    Backquote Minus Equal BracketLeft BracketRight Backslash Semicolon Quote Comma Period Slash IntlBackslash
    NumpadMultiply NumpadAdd NumpadSubtract NumpadDecimal NumpadDivide);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MouseButton { Left, Right, Middle, Back, Forward, Other(u16) }

/// The game's size: the TV's 720p (the GamePad shows the same frame scaled to 854x480).
const SIZE: (usize, usize) = (1280, 720);
/// Cursor speed at full stick tilt, px/s; wheel notches per second at full right-stick tilt.
const STICK_SPEED: f32 = 1200.0;
const WHEEL_SPEED: f32 = 12.0;

/// What a controller holds this update, in the game's terms.
#[derive(Default)]
struct Pad { keys: Vec<KeyCode>, buttons: Vec<MouseButton>, stick: (f32, f32), wheel: f32, point: Option<(f32, f32)> }

#[derive(Default)]
struct State { mouse: (f32, f32), buttons: HashSet<MouseButton>, clicked: Vec<MouseButton>, keys: HashSet<KeyCode>, pressed: Vec<KeyCode>,
    /// key repeats (stable's own timer, see `update`), and wheel notches (+ = up) seen by the last `update`
    repeated: Vec<KeyCode>, wheel: f32,
    /// the repeat timer (ms), the last `update`, the game had the foreground then
    repeat_tick: f64, last_update: Option<Instant>, was_focused: bool,
    /// fractional wheel notches not yet worth a whole one
    wheel_frac: f32,
    typed: String, edits: Vec<crate::text_edit::Edit>,
    focused: bool,
    input: Input,
    /// buttons, keys, wheel and typed text are dropped (`block_input`); the cursor still moves
    blocked: bool,
    /// ProcUI said the app is closing
    exiting: bool }

pub struct Window { gpu: Gpu, st: State,
    /// letterboxing: the game's size and its top-left in the frame (the crash window, centred), None: the game fills it
    game: Option<((usize, usize), (i32, i32))>,
    /// glFinish after each present (ForceFrameFlush)
    pub force_flush: bool,
    /// ms the last `present` spent submitting the draw list, and swapping (waiting for the TV's flip)
    pub prof: (f64, f64),
    /// the crash window's size: kept centred
    dialog: Option<(usize, usize)>,
    /// the system keyboard (made at the first press on a text box), and the text boxes of the last frame shown
    keyboard: Option<Keyboard>, boxes: Vec<TextBox> }


impl Window {
    /// `res`: the resource DLLs with stable's shaders. The size, fullscreen and GLES arguments are ignored: the console's screens are fixed.
    pub fn new(title: &str, _w: usize, _h: usize, _fullscreen: bool, _gles: bool, res: &[&Resources]) -> Result<Self, String> {
        Self::open(title, res, None)
    }

    /// The crash window, drawn `w` × `h` in the middle of the screens.
    pub fn dialog(title: &str, w: usize, h: usize, res: &[&Resources]) -> Result<Self, String> {
        let mut win = Self::open(title, res, Some((w, h)))?;
        win.set_input(Input { os_cursor: true, confine: false, ..win.st.input });
        Ok(win)
    }

    fn open(_title: &str, res: &[&Resources], dialog: Option<(usize, usize)>) -> Result<Self, String> {
        crate::cafe::init_system();
        // (the crash window gets a handle to the game's GPU context)
        let gpu = Gpu::new(unsafe { glow::Context::new(SIZE.0 as u32, SIZE.1 as u32)? }, res)?;
        let st = State { focused: true, was_focused: true, mouse: (SIZE.0 as f32 / 2.0, SIZE.1 as f32 / 2.0), ..State::default() };
        let mut win = Self { gpu, st, game: None, force_flush: false, prof: (0.0, 0.0), dialog, keyboard: None, boxes: vec![] };
        win.centre_dialog();
        Ok(win)
    }

    fn centre_dialog(&mut self) {
        if let Some((w, h)) = self.dialog { self.game = Some(((w, h), ((SIZE.0 as i32 - w as i32) / 2, (SIZE.1 as i32 - h as i32) / 2))) }
    }

    /// The pointer is over the game's area (the crash window's).
    pub fn mouse_inside(&self) -> bool { let (m, s) = (self.get_mouse_pos(), self.get_size()); m.0 >= 0.0 && m.1 >= 0.0 && m.0 < s.0 as f32 && m.1 < s.1 as f32 }

    /// The system's messages (HOME menu, closing) and the controllers; `is_key_pressed` reports presses seen by this call.
    pub fn update(&mut self) {
        if crate::crash::crashed() { crate::crash::run_screen() }
        self.process_messages();
        let now = Instant::now();
        let dt = self.st.last_update.map_or(0.0, |t| (now - t).as_secs_f32()).min(0.1);
        let st = &mut self.st;
        st.pressed.clear();
        st.clicked.clear();
        st.repeated.clear();
        st.typed.clear();
        st.edits.clear();
        // shortcut: no clipboard (copies are dropped, nothing to paste) and no USB keyboard; add them when wanted
        let _ = crate::text_edit::take_copied();
        st.wheel = 0.0;
        let pad = read_gamepad();
        let remotes = [0, 1, 2, 3].map(|c| read_remote(wpad::Channel(c)));
        // the keyboard sees every frame's controllers; while it is up they are its alone (held buttons are still tracked, so the press
        // that closed it isn't a new one for the game)
        let keyboard_up = self.keyboard.as_ref().is_some_and(Keyboard::is_open);
        if let Some(k) = &mut self.keyboard {
            match k.update(pad.as_ref(), &remotes) {
                Outcome::Done(text) => st.edits.push(Edit::replace(&text)),
                Outcome::Cancelled | Outcome::Nothing => {}
            }
        }
        let pads = std::iter::once(pad.as_ref().map(gamepad)).chain(remotes.iter().map(|r| r.as_ref().map(remote)));
        let (mut keys, mut buttons) = (HashSet::new(), HashSet::new());
        for p in pads.flatten() {
            keys.extend(p.keys.iter().copied());
            buttons.extend(p.buttons.iter().copied());
            if keyboard_up { continue }
            st.mouse.0 += p.stick.0 * STICK_SPEED * dt;
            st.mouse.1 -= p.stick.1 * STICK_SPEED * dt;
            st.wheel_frac += p.wheel * WHEEL_SPEED * dt;
            if let Some(at) = p.point { st.mouse = at }
        }
        st.mouse = (st.mouse.0.clamp(0.0, SIZE.0 as f32 - 1.0), st.mouse.1.clamp(0.0, SIZE.1 as f32 - 1.0));
        for &k in &keys { if st.keys.insert(k) && !keyboard_up { st.pressed.push(k); st.push_edit(k, String::new()); } }
        st.keys.retain(|k| keys.contains(k));
        for &b in &buttons { if st.buttons.insert(b) && !keyboard_up { st.clicked.push(b) } }
        st.buttons.retain(|b| buttons.contains(b));
        if keyboard_up { st.keys.clear() }
        // a press on a text box brings the keyboard up with its text (the press still reaches the game, which focuses the box)
        if st.clicked.contains(&MouseButton::Left) && !st.blocked {
            let (o, m) = (self.game.map_or((0.0, 0.0), |g| (g.1 .0 as f32, g.1 .1 as f32)), st.mouse);
            let at = (m.0 - o.0, m.1 - o.1);
            if let Some(b) = self.boxes.iter().find(|b| at.0 >= b.rect[0] && at.0 < b.rect[2] && at.1 >= b.rect[1] && at.1 < b.rect[3]) {
                if self.keyboard.is_none() { self.keyboard = Keyboard::new() }
                if let Some(k) = &mut self.keyboard { k.open(&b.text, b.password) }
            }
        }
        let n = st.wheel_frac.trunc();
        st.wheel += n;
        st.wheel_frac -= n;
        if st.blocked {
            (st.pressed.clear(), st.clicked.clear(), st.repeated.clear(), st.typed.clear(), st.edits.clear(), st.buttons.clear(), st.keys.clear());
            st.wheel = 0.0;
        }
        st.step_repeat(now);
    }

    /// ProcUI: give the foreground's memory back when asked, wait in the background, take it back; mark the window closed when exiting.
    fn process_messages(&mut self) {
        if self.st.exiting || crate::cafe::exiting() { self.st.exiting = true; return }
        loop {
            match unsafe { proc_ui::process_messages(1) } {
                proc_ui::Status::RELEASE_FOREGROUND => { self.gpu.gl.release_foreground(); self.st.focused = false; unsafe { proc_ui::draw_done_release() } }
                proc_ui::Status::EXITING => { self.st.exiting = true; crate::cafe::set_exiting(); return }
                proc_ui::Status::IN_FOREGROUND => {
                    if !self.st.focused { self.gpu.gl.acquire_foreground(); self.st.focused = true }
                    return;
                }
                _ => {}
            }
        }
    }

    /// Drop every button / key / wheel / text event from the next `update` on (stable's input handling off); the cursor keeps moving.
    pub fn block_input(&mut self, on: bool) { self.st.blocked = on }
    /// Mouse options for the next `update`s (the console's pointer is always the game's own).
    pub fn set_input(&mut self, i: Input) { self.st.input = i }
    /// The screens can't fade: no-op.
    pub fn set_opacity(&mut self, _a: f64) {}
    /// Open until the system closes the app (HOME → Close).
    pub fn is_open(&self) -> bool { !self.st.exiting }
    /// No files are dropped on a console.
    pub fn take_dropped(&mut self) -> Vec<std::path::PathBuf> { vec![] }
    pub fn push_dropped(&mut self, _p: std::path::PathBuf) {}
    pub fn take_close_request(&mut self) -> bool { false }
    /// The game's size: the frame, or the letterboxed area within it.
    pub fn get_size(&self) -> (usize, usize) { self.game.map_or(SIZE, |g| g.0) }
    pub fn window_size(&self) -> (usize, usize) { SIZE }
    fn offset(&self) -> (f32, f32) { self.game.map_or((0.0, 0.0), |g| (g.1 .0 as f32, g.1 .1 as f32)) }
    /// Cursor position in game pixels.
    pub fn get_mouse_pos(&self) -> (f32, f32) { let o = self.offset(); (self.st.mouse.0 - o.0, self.st.mouse.1 - o.1) }
    pub fn set_mouse_pos(&mut self, p: (f32, f32)) { let o = self.offset(); self.st.mouse = (p.0 + o.0, p.1 + o.1) }
    pub fn set_letterbox(&mut self, g: Option<((usize, usize), (i32, i32))>) { self.game = g }
    pub fn desktop_size(&self) -> (u32, u32) { (SIZE.0 as u32, SIZE.1 as u32) }
    pub fn video_modes(&self) -> Vec<(u32, u32)> { vec![self.desktop_size()] }
    /// GX2 runs the game's GLSL ES shaders (stable: OpenGL ES on ANGLE).
    pub fn gles(&self) -> bool { true }
    pub fn can_change_to(&self, size: (u32, u32)) -> bool { self.video_modes().contains(&size) }
    /// The screens are always "fullscreen": no-op.
    pub fn set_display(&mut self, _d: Display) {}
    pub fn leave_fullscreen(&self) {}

    pub fn get_mouse_down(&self, b: MouseButton) -> bool { self.st.buttons.contains(&b) }
    /// Held mouse buttons as stable's input bits: 1 = left, 2 = right.
    pub fn mouse_buttons(&self) -> i32 { self.get_mouse_down(MouseButton::Left) as i32 | (self.get_mouse_down(MouseButton::Right) as i32) << 1 }
    pub fn is_key_down(&self, k: KeyCode) -> bool { self.st.keys.contains(&k) }
    pub fn is_mouse_pressed(&self, b: MouseButton) -> bool { self.st.clicked.contains(&b) }
    pub fn is_key_pressed(&self, k: KeyCode) -> bool { self.st.pressed.contains(&k) }
    pub fn key_repeats(&self, k: KeyCode) -> usize { self.st.repeated.iter().filter(|&&r| r == k).count() }
    pub fn wheel(&self) -> f32 { self.st.wheel }
    pub fn typed(&self) -> &str { &self.st.typed }
    pub fn set_title(&self, _t: &str) {}

    /// Draw the list and read the frame back (0x00RRGGBB rows, top first) without presenting it.
    pub fn capture(&mut self, cv: &Canvas) -> Vec<u32> {
        self.gpu.unbind();
        self.gpu.draw(cv);
        let mut px = vec![0u8; cv.w * cv.h * 4];
        unsafe { self.gpu.gl.read_pixels(0, 0, cv.w as i32, cv.h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px))) }
        (0..cv.h).rev().flat_map(|y| px[y * cv.w * 4..][..cv.w * 4].chunks(4).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect::<Vec<_>>()).collect()
    }

    /// The game has the foreground (stable's `Game.IsActive`).
    pub fn focused(&self) -> bool { self.st.focused }
    pub fn minimized(&self) -> bool { !self.st.focused }
    pub fn refresh_rate(&self) -> f64 { 60.0 }
    pub fn monitor_height(&self) -> Option<usize> { Some(SIZE.1) }
    pub fn max_texture_size(&self) -> i32 { unsafe { self.gpu.gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) } }

    fn frame_rect(&self, cv: &Canvas) -> ((usize, usize), (i32, i32)) { ((cv.w, cv.h), self.game.map_or((0, 0), |g| g.1)) }

    /// Draw the list, read the frame back as RGB rows (top first), then present.
    pub fn present_captured(&mut self, cv: &Canvas) -> Vec<u8> {
        let mut px = vec![0u8; cv.w * cv.h * 4];
        let (win, (size, at)) = (self.window_size(), self.frame_rect(cv));
        self.gpu.draw_in(cv, win, at, size);
        unsafe { self.gpu.gl.read_pixels(0, 0, cv.w as i32, cv.h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px))) }
        self.gpu.unbind();
        self.swap();
        (0..cv.h).rev().flat_map(|y| px[y * cv.w * 4..][..cv.w * 4].chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>()).collect()
    }

    pub fn minimize(&self) {}

    /// Draw the list on the GPU and present it.
    pub fn present(&mut self, cv: Canvas) {
        let cv = &cv;
        let (win, (size, at)) = (self.window_size(), self.frame_rect(cv));
        let t = Instant::now();
        self.gpu.draw_in(cv, win, at, size);
        self.gpu.unbind();
        let t1 = Instant::now();
        self.swap();
        self.prof = ((t1 - t).as_secs_f64() * 1000.0, t1.elapsed().as_secs_f64() * 1000.0);
    }

    fn swap(&mut self) {
        self.boxes = crate::text_edit::take_text_boxes();
        let keyboard = self.keyboard.as_ref().filter(|k| k.is_open());
        if self.st.focused { self.gpu.gl.present(&|tv| if let Some(k) = keyboard { k.draw(tv) }) } else { std::thread::sleep(Duration::from_millis(16)) }
    }
}

/// The GamePad's state this update.
fn read_gamepad() -> Option<vpad::Status> {
    let mut s: vpad::Status = unsafe { std::mem::zeroed() };
    let mut err = vpad::Error::SUCCESS;
    (unsafe { vpad::read(vpad::Channel::C0, &mut s, 1, &mut err) } > 0 && err == vpad::Error::SUCCESS).then_some(s)
}

/// A Wii Remote's (with its extension's) state on `chan` this update.
fn read_remote(chan: wpad::Channel) -> Option<kpad::Status> {
    let mut s: kpad::Status = unsafe { std::mem::zeroed() };
    (unsafe { kpad::read(chan, &mut s, 1) } > 0 && s.wpad_err == 0).then_some(s)
}

/// The GamePad as the game's input: touch, buttons and sticks.
fn gamepad(s: &vpad::Status) -> Pad {
    let held = |b: vpad::Button| s.hold.contains(b);
    let mut p = Pad { stick: (s.left_stick.x, s.left_stick.y), wheel: s.right_stick.y, ..Pad::default() };
    use vpad::Button as B;
    for (b, k) in [(B::ZL, KeyCode::KeyZ), (B::L, KeyCode::KeyZ), (B::ZR, KeyCode::KeyX), (B::R, KeyCode::KeyX), (B::X, KeyCode::Enter), (B::Y, KeyCode::Space),
        (B::PLUS, KeyCode::Escape), (B::MINUS, KeyCode::F1), (B::UP, KeyCode::ArrowUp), (B::DOWN, KeyCode::ArrowDown), (B::LEFT, KeyCode::ArrowLeft), (B::RIGHT, KeyCode::ArrowRight)] {
        if held(b) { p.keys.push(k) }
    }
    for (b, m) in [(B::A, MouseButton::Left), (B::B, MouseButton::Right)] { if held(b) { p.buttons.push(m) } }
    if s.tp_normal.touched != 0 {
        let mut c: vpad::TouchData = unsafe { std::mem::zeroed() };
        unsafe { vpad::get_tp_calibrated_point(vpad::Channel::C0, &mut c, &s.tp_normal) };
        // calibrated points are in the TV's 1280x720
        if c.validity == vpad::TouchValidity::VALID {
            p.point = Some((c.x as f32 * SIZE.0 as f32 / 1280.0, c.y as f32 * SIZE.1 as f32 / 720.0));
            p.buttons.push(MouseButton::Left);
        }
    }
    p
}

/// A Wii Remote (pointer and buttons) or a Pro / Classic Controller as the game's input.
fn remote(s: &kpad::Status) -> Pad {
    let mut p = Pad::default();
    // device types: 31 = Pro Controller, 2 = Classic Controller (both on the Remote's channel), else the Remote itself
    match s.dev_type {
        31 => {
            let u = unsafe { s.ex_status.uc };
            use kpad::UcButton as B;
            let held = |b: B| u.hold.0 & b.0 != 0;
            p.stick = (u.l_stick.x, u.l_stick.y);
            p.wheel = u.r_stick.y;
            for (b, k) in [(B::ZL, KeyCode::KeyZ), (B::L, KeyCode::KeyZ), (B::ZR, KeyCode::KeyX), (B::R, KeyCode::KeyX), (B::X, KeyCode::Enter), (B::Y, KeyCode::Space),
                (B::PLUS, KeyCode::Escape), (B::MINUS, KeyCode::F1), (B::UP, KeyCode::ArrowUp), (B::DOWN, KeyCode::ArrowDown), (B::LEFT, KeyCode::ArrowLeft), (B::RIGHT, KeyCode::ArrowRight)] {
                if held(b) { p.keys.push(k) }
            }
            for (b, m) in [(B::A, MouseButton::Left), (B::B, MouseButton::Right)] { if held(b) { p.buttons.push(m) } }
        }
        2 => {
            let c = unsafe { s.ex_status.cl };
            use kpad::ClButton as B;
            let held = |b: B| c.hold.0 & b.0 != 0;
            p.stick = (c.l_stick.x, c.l_stick.y);
            p.wheel = c.r_stick.y;
            for (b, k) in [(B::ZL, KeyCode::KeyZ), (B::L, KeyCode::KeyZ), (B::ZR, KeyCode::KeyX), (B::R, KeyCode::KeyX), (B::X, KeyCode::Enter), (B::Y, KeyCode::Space),
                (B::PLUS, KeyCode::Escape), (B::MINUS, KeyCode::F1), (B::UP, KeyCode::ArrowUp), (B::DOWN, KeyCode::ArrowDown), (B::LEFT, KeyCode::ArrowLeft), (B::RIGHT, KeyCode::ArrowRight)] {
                if held(b) { p.keys.push(k) }
            }
            for (b, m) in [(B::A, MouseButton::Left), (B::B, MouseButton::Right)] { if held(b) { p.buttons.push(m) } }
        }
        _ => {
            use kpad::Button as B;
            let held = |b: B| s.hold.0 & b.0 != 0;
            for (b, k) in [(B::ONE, KeyCode::KeyZ), (B::TWO, KeyCode::KeyX), (B::PLUS, KeyCode::Escape), (B::MINUS, KeyCode::F1),
                (B::UP, KeyCode::ArrowUp), (B::DOWN, KeyCode::ArrowDown), (B::LEFT, KeyCode::ArrowLeft), (B::RIGHT, KeyCode::ArrowRight)] {
                if held(b) { p.keys.push(k) }
            }
            for (b, m) in [(B::A, MouseButton::Left), (B::B, MouseButton::Right)] { if held(b) { p.buttons.push(m) } }
            // the pointer: -1..1 across the screen, y down
            if s.dpd_valid_fg > 0 { p.point = Some(((s.pos.x + 1.0) / 2.0 * SIZE.0 as f32, (s.pos.y + 1.0) / 2.0 * SIZE.1 as f32)) }
        }
    }
    p
}

include!("../window_shared.rs");
