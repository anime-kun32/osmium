//! The browser build's window (same API as the desktop `window`): the page's canvas, drawn by a WebGL 1 context on this thread.
//! The page queues its input events in a shared ring that `update` drains (`osm.win_poll`); `present` hands the finished frame to the page.
use crate::{
    draw::Canvas,
    gpu::Gpu,
    web::gl::{self as glow, HasContext},
};
use osm_assets::Resources;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

macro_rules! keys { ($($k:ident)*) => {
    /// Physical keys by their position (the names of the DOM's `KeyboardEvent.code`, like winit's `KeyCode`).
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub enum KeyCode { $($k),* }
    const KEYS: &[KeyCode] = &[$(KeyCode::$k),*];
    const KEY_NAMES: &[&str] = &[$(stringify!($k)),*];
} }
keys!(KeyA KeyB KeyC KeyD KeyE KeyF KeyG KeyH KeyI KeyJ KeyK KeyL KeyM KeyN KeyO KeyP KeyQ KeyR KeyS KeyT KeyU KeyV KeyW KeyX KeyY KeyZ
    Digit0 Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Numpad0 Numpad1 Numpad2 Numpad3 Numpad4 Numpad5 Numpad6 Numpad7 Numpad8 Numpad9
    F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 F13 F14 F15 F16 F17 F18 F19 F20 F21 F22 F23 F24 F35
    Escape Space Enter NumpadEnter Tab Backspace ArrowLeft ArrowRight ArrowUp ArrowDown Insert Delete Home End PageUp PageDown CapsLock NumLock ScrollLock
    PrintScreen Pause ShiftLeft ShiftRight ControlLeft ControlRight AltLeft AltRight SuperLeft SuperRight ContextMenu
    Backquote Minus Equal BracketLeft BracketRight Backslash Semicolon Quote Comma Period Slash IntlBackslash
    NumpadMultiply NumpadAdd NumpadSubtract NumpadDecimal NumpadDivide);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    Other(u16),
}

mod sys {
    #[link(wasm_import_module = "osm")]
    extern "C" {
        /// Make the WebGPU or WebGL context on this thread, learn the key names (newline-separated, in `KeyCode` order). 0: neither;
        /// 1: WebGL as the fallback (no WebGPU in this browser); 2: WebGPU; 3: WebGL as the page asked (`?renderer=webgl`)
        pub fn win_open(names: *const u8, len: usize) -> u32;
        /// [canvas w, h (px), screen w, h (px), refresh Hz, focused, hidden, pointer x, y, browser fullscreen]
        pub fn win_info(out: *mut f64);
        /// Queued events into `out` (4 numbers each, see `Window::update`), how many
        pub fn win_poll(out: *mut f64, cap: usize) -> usize;
        /// The frame drawn since the last call goes on the page
        pub fn win_present();
        pub fn win_title(s: *const u8, len: usize);
        pub fn win_opacity(a: f64);
        /// 0 windowed at w x h, 1 borderless, 2 fullscreen at w x h, 3 leave fullscreen
        pub fn win_display(mode: u32, w: u32, h: u32);
        pub fn win_cursor(visible: u32);
        /// Confine the cursor (the page locks the pointer on the next click) or let it go
        pub fn win_confine(on: u32);
        /// The text boxes on screen (`n` rects of 4 f32: x0, y0, x1, y1 px): a tap on one brings up a touch screen's keyboard
        pub fn win_text_boxes(rects: *const f32, n: usize);
    }
}

// event kinds of `win_poll`
const KEY_DOWN: u32 = 1;
const KEY_UP: u32 = 2;
const TEXT: u32 = 3;
const MOVE: u32 = 4;
const BUTTON_DOWN: u32 = 5;
const BUTTON_UP: u32 = 6;
const WHEEL: u32 = 7;
const FOCUS: u32 = 8;
const INSIDE: u32 = 9;
const RESIZE: u32 = 10;
const DROP: u32 = 11;
const HIDDEN: u32 = 12;
const FULLSCREEN: u32 = 13;

#[derive(Default)]
struct State {
    /// set by `drop_taps` until the next `update`
    loaded: bool,
    mouse: (f32, f32),
    buttons: HashSet<MouseButton>,
    clicked: Vec<MouseButton>,
    keys: HashSet<KeyCode>,
    pressed: Vec<KeyCode>,
    /// key repeats (stable's own timer, see `update`), and wheel notches (+ = up) seen by the last `update`
    repeated: Vec<KeyCode>,
    wheel: f32,
    /// the repeat timer (ms), the last `update`, the window was focused then
    repeat_tick: f64,
    last_update: Option<Instant>,
    was_focused: bool,
    dropped: Vec<std::path::PathBuf>,
    /// fractional wheel notches (touchpads) not yet worth a whole one
    wheel_frac: f32,
    typed: String,
    edits: Vec<crate::text_edit::Edit>,
    focused: bool,
    hidden: bool,
    input: Input,
    /// buttons, keys, wheel and typed text are dropped (`block_input`); the cursor still moves
    blocked: bool,
    /// the canvas's size in px
    size: (usize, usize),
    /// the browser went in / out of fullscreen since `take_fullscreen_change`
    fullscreen: Option<bool>,
    touch: Touch,
}

pub struct Window {
    gpu: Gpu,
    st: State,
    /// stable's open fade: opacity and the time of its last 10 ms timer tick, until it reaches 1
    fade_in: Option<(f64, Instant)>,
    /// letterboxing: the game's size and its top-left in the window (None: the game fills the window)
    game: Option<((usize, usize), (i32, i32))>,
    /// a drawn menu bar's strip
    inset: crate::menubar::Inset,
    /// the screen's size when the game started; refresh rate; glFinish after each present (ForceFrameFlush)
    desktop: (u32, u32),
    refresh: f64,
    pub force_flush: bool,
    /// ms the last `present` spent submitting the draw list, and swapping (not measured here)
    pub prof: (f64, f64),
    /// rendering with WebGL because the browser has no WebGPU
    webgl_fallback: bool,
    /// what the page was last told about confining (None: nothing yet) and about the text boxes on screen
    confine: Option<bool>,
    text_boxes: Vec<[f32; 4]>,
    /// the crash window's size: kept centred on the page
    dialog: Option<(usize, usize)>,
}

fn info() -> [f64; 10] {
    let mut i = [0.0; 10];
    unsafe { sys::win_info(i.as_mut_ptr()) };
    i
}

impl Window {
    /// `res`: the resource DLLs with stable's shaders. `fullscreen`: over the whole screen (`set_display` changes it later). The context
    /// is always WebGL 1 (OpenGL ES 2.0), whatever `_gles` asks.
    /// HDR output: never here (SDR only).
    pub fn hdr(&self) -> bool {
        false
    }
    pub fn new(
        title: &str,
        w: usize,
        h: usize,
        fullscreen: bool,
        _gles: bool,
        _hdr: bool,
        res: &[&Resources],
    ) -> Result<Self, String> {
        let names = KEY_NAMES.join("\n");
        let renderer = unsafe { sys::win_open(names.as_ptr(), names.len()) };
        if renderer == 0 {
            return Err("this browser has neither WebGPU nor WebGL".into());
        }
        let i = info();
        let st = State {
            size: (i[0] as usize, i[1] as usize),
            focused: i[5] != 0.0,
            was_focused: i[5] != 0.0,
            hidden: i[6] != 0.0,
            mouse: (i[7] as f32, i[8] as f32),
            ..State::default()
        };
        let gpu = Gpu::new(unsafe { glow::Context::new() }, res, false)?;
        let mut win = Self {
            gpu,
            st,
            fade_in: Some((0.0, Instant::now())),
            game: None,
            inset: Default::default(),
            desktop: (i[2] as u32, i[3] as u32),
            refresh: i[4],
            force_flush: false,
            prof: (0.0, 0.0),
            webgl_fallback: renderer == 1,
            confine: None,
            text_boxes: vec![],
            dialog: None,
        };
        win.set_title(title);
        win.apply_opacity(0.0);
        win.set_display(if fullscreen {
            Display::Borderless
        } else {
            Display::Windowed(w as u32, h as u32)
        });
        unsafe { sys::win_cursor(0) }
        Ok(win)
    }

    /// The crash window, drawn `w` × `h` in the middle of the page (black around it) with the browser's pointer shown.
    pub fn dialog(title: &str, w: usize, h: usize, res: &[&Resources]) -> Result<Self, String> {
        let i = info();
        let st = State {
            size: (i[0] as usize, i[1] as usize),
            focused: i[5] != 0.0,
            was_focused: i[5] != 0.0,
            hidden: i[6] != 0.0,
            mouse: (i[7] as f32, i[8] as f32),
            ..State::default()
        };
        let gpu = Gpu::new(unsafe { glow::Context::new() }, res, false)?;
        let mut win = Self {
            gpu,
            st,
            fade_in: Some((0.0, Instant::now())),
            game: None,
            inset: Default::default(),
            desktop: (i[2] as u32, i[3] as u32),
            refresh: i[4],
            force_flush: false,
            prof: (0.0, 0.0),
            webgl_fallback: false,
            confine: None,
            text_boxes: vec![],
            dialog: Some((w, h)),
        };
        win.set_title(title);
        // the crash window shows at once (no fade-in like the game window's)
        win.set_opacity(1.0);
        // the crash window is a small window on the page: the browser leaves fullscreen for it
        win.leave_fullscreen();
        win.set_input(Input {
            os_cursor: true,
            confine: false,
            ..win.st.input
        });
        unsafe { sys::win_cursor(1) }
        win.centre_dialog();
        Ok(win)
    }

    fn centre_dialog(&mut self) {
        if let Some((w, h)) = self.dialog {
            self.game = Some((
                (w, h),
                (
                    (self.st.size.0 as i32 - w as i32) / 2,
                    (self.st.size.1 as i32 - h as i32) / 2,
                ),
            ))
        }
    }

    /// The pointer is over the game's area (the crash window's).
    pub fn mouse_inside(&self) -> bool {
        let (m, s) = (self.get_mouse_pos(), self.get_size());
        m.0 >= 0.0 && m.1 >= 0.0 && m.0 < s.0 as f32 && m.1 < s.1 as f32
    }

    /// Process pending events (non-blocking); `is_key_pressed` reports presses seen by this call.
    pub fn update(&mut self) {
        // the game crashed on another thread: the crash window takes over here (the game's window never updates again)
        if crate::crash::crashed() {
            crate::crash::run_screen()
        }
        self.centre_dialog();
        let st = &mut self.st;
        st.pressed.clear();
        st.clicked.clear();
        st.repeated.clear();
        st.typed.clear();
        st.edits.clear();
        // shortcut: no clipboard in the browser build (copies are dropped, pastes are empty); wire up the page's clipboard events when wanted
        let _ = crate::text_edit::take_copied();
        st.wheel = 0.0;
        let mut ev = [0f64; 4 * 256];
        loop {
            let n = unsafe { sys::win_poll(ev.as_mut_ptr(), 256) };
            for e in ev[..n * 4].chunks_exact(4) {
                st.event(e[0] as u32, e[1], e[2], e[3])
            }
            if n < 256 {
                break;
            }
        }
        if std::mem::take(&mut st.loaded) {
            st.pressed.retain(|k| st.keys.contains(k));
            st.clicked.retain(|b| st.buttons.contains(b));
        }
        if st.blocked {
            (
                st.pressed.clear(),
                st.clicked.clear(),
                st.repeated.clear(),
                st.typed.clear(),
                st.edits.clear(),
                st.buttons.clear(),
                st.keys.clear(),
            );
            st.wheel = 0.0;
        }
        st.step_repeat(Instant::now());
        // A 10 ms WinForms timer adds max(0.01, (1 - opacity) * 0.1) per tick (~320 ms to opaque)
        if let Some((a, last)) = &mut self.fade_in {
            let a0 = *a;
            // missed ticks coalesce into one, like WinForms timers
            let due = last.elapsed().as_millis() / 10;
            if due > 0 {
                *last += Duration::from_millis(due as u64 * 10);
                *a = (*a + f64::max(0.01, (1.0 - *a) * 0.1)).min(1.0)
            }
            let a = *a;
            if a >= 1.0 {
                self.fade_in = None
            }
            if a != a0 {
                self.apply_opacity(a)
            }
        }
    }

    /// A screen finished loading: the next `update` leaves out keys and buttons tapped meanwhile, keeping those still held.
    pub fn drop_taps(&mut self) {
        self.st.loaded = true
    }

    /// Drop every button / key / wheel / text event from the next `update` on (stable's input handling off); the cursor keeps moving.
    pub fn block_input(&mut self, on: bool) {
        self.st.blocked = on
    }

    /// Mouse options for the next `update`s.
    /// Confining = the page's pointer lock (taken on a click: browsers allow it only from a user gesture), let go while the OS pointer
    /// shows (exit, watching).
    /// shortcut: raw input (sensitivity, absolute tablets) isn't applied: the cursor follows the browser's pointer movement
    pub fn set_input(&mut self, i: Input) {
        if self.st.input.os_cursor != i.os_cursor {
            unsafe { sys::win_cursor(i.os_cursor as u32) }
        }
        let confine = i.confine && !i.os_cursor;
        if self.confine != Some(confine) {
            self.confine = Some(confine);
            unsafe { sys::win_confine(confine as u32) }
        }
        self.st.input = i;
    }

    /// Canvas opacity (0..1); stops the opening fade.
    pub fn set_opacity(&mut self, a: f64) {
        self.fade_in = None;
        self.apply_opacity(a)
    }
    fn apply_opacity(&self, a: f64) {
        unsafe { sys::win_opacity(a) }
    }

    /// The page can't be closed from inside, so the window stays open.
    pub fn is_open(&self) -> bool {
        true
    }
    /// Files dropped on the page since the last call; `push_dropped` queues more.
    pub fn take_dropped(&mut self) -> Vec<std::path::PathBuf> {
        std::mem::take(&mut self.st.dropped)
    }
    pub fn push_dropped(&mut self, p: std::path::PathBuf) {
        self.st.dropped.push(p)
    }
    /// No close requests on a page.
    pub fn take_close_request(&mut self) -> bool {
        false
    }
    /// The game's size: the canvas, or the letterboxed area within it.
    pub fn get_size(&self) -> (usize, usize) {
        self.inset
            .game(self.game.map_or_else(|| self.window_size(), |g| g.0))
    }
    /// Where the frame goes in the canvas: its size there, and its top-left. A page has no video mode to emulate, so the frame is always
    /// drawn at the canvas's own size and only shifted by the letterbox offset.
    fn frame_rect(&self, cv: &Canvas) -> ((usize, usize), (i32, i32)) {
        ((cv.w, cv.h), self.game.map_or((0, 0), |g| g.1))
    }
    /// The canvas's size in px.
    pub fn window_size(&self) -> (usize, usize) {
        self.st.size
    }
    fn offset(&self) -> (f32, f32) {
        self.game
            .map_or((0.0, 0.0), |g| (g.1 .0 as f32, g.1 .1 as f32))
    }
    /// Cursor position in game pixels (the canvas's, less the letterbox offset).
    pub fn get_mouse_pos(&self) -> (f32, f32) {
        let o = self.offset();
        (
            self.st.mouse.0 - o.0,
            self.st.mouse.1 - o.1 - self.inset.px as f32,
        )
    }
    /// shortcut: pages can't move the pointer, so this is a no-op; upgrade with pointer lock and a cursor of our own
    pub fn set_mouse_pos(&mut self, _p: (f32, f32)) {}

    pub fn set_letterbox(&mut self, g: Option<((usize, usize), (i32, i32))>) {
        self.game = g
    }

    /// A strip of `px` at the top of the frame for a drawn menu bar (0: none): the game gets the rest (`get_size`, the mouse).
    pub fn set_bar(&mut self, px: usize) {
        self.inset.px = px;
        if px == 0 {
            self.inset.chrome = None
        }
    }
    /// The drawn bar's canvas (frame-sized) for the next `present`.
    pub fn set_chrome(&mut self, cv: crate::draw::Canvas) {
        self.inset.chrome = Some(cv)
    }
    /// The frame's size: the game's plus the bar's strip.
    pub fn frame_size(&self) -> (usize, usize) {
        let g = self.get_size();
        (g.0, g.1 + self.inset.px)
    }
    /// No native menu bars here (the editor draws its own).
    pub fn native_menu(&self) -> bool {
        false
    }
    pub fn set_menu(&mut self, _m: Option<Vec<crate::menubar::Item>>) {}
    pub fn take_menu_clicks(&mut self) -> Vec<u32> {
        vec![]
    }
    pub fn set_maximizable(&self, _on: bool) {}
    /// The display's scale (DPI / 96).
    pub fn scale_factor(&self) -> f32 {
        1.0
    }
    /// The screen's resolution when the game started.
    pub fn desktop_size(&self) -> (u32, u32) {
        self.desktop
    }
    /// A page can't change the screen's mode: its only "mode" is the screen's own.
    pub fn video_modes(&self) -> Vec<(u32, u32)> {
        vec![self.desktop]
    }
    /// WebGL is OpenGL ES (stable: running on ANGLE).
    pub fn gles(&self) -> bool {
        true
    }
    /// Rendering with WebGL because this browser has no WebGPU (not because the page asked for WebGL).
    pub fn webgl_fallback(&self) -> bool {
        self.webgl_fallback
    }
    pub fn can_change_to(&self, size: (u32, u32)) -> bool {
        self.video_modes().contains(&size)
    }

    /// Borderless and exclusive both make the page fullscreen, windowed leaves it; the canvas is always the whole page either way.
    pub fn set_display(&mut self, d: Display) {
        let (m, w, h) = match d {
            Display::Windowed(w, h) => (0, w, h),
            Display::Borderless => (1, 0, 0),
            Display::Exclusive(w, h) => (2, w, h),
        };
        unsafe { sys::win_display(m, w, h) }
    }
    pub fn leave_fullscreen(&self) {
        unsafe { sys::win_display(3, 0, 0) }
    }
    /// The browser is fullscreen now (the page's own fullscreen or the browser's, F11).
    pub fn page_fullscreen(&self) -> bool {
        info()[9] != 0.0
    }
    /// The browser went in (true) or out of fullscreen since the last call, by the player or by `set_display`.
    pub fn take_fullscreen_change(&mut self) -> Option<bool> {
        self.st.fullscreen.take()
    }

    pub fn get_mouse_down(&self, b: MouseButton) -> bool {
        self.st.buttons.contains(&b)
    }
    /// Held mouse buttons as stable's input bits: 1 = left, 2 = right.
    pub fn mouse_buttons(&self) -> i32 {
        self.get_mouse_down(MouseButton::Left) as i32
            | (self.get_mouse_down(MouseButton::Right) as i32) << 1
    }
    pub fn is_key_down(&self, k: KeyCode) -> bool {
        self.st.keys.contains(&k)
    }
    pub fn is_mouse_pressed(&self, b: MouseButton) -> bool {
        self.st.clicked.contains(&b)
    }
    pub fn is_key_pressed(&self, k: KeyCode) -> bool {
        self.st.pressed.contains(&k)
    }
    pub fn key_repeats(&self, k: KeyCode) -> usize {
        self.st.repeated.iter().filter(|&&r| r == k).count()
    }
    pub fn wheel_notches(&self) -> f32 {
        self.st.wheel
    }
    pub fn wheel(&self) -> f32 {
        if self.st.wheel == 0.0 {
            0.0
        } else {
            self.st.wheel.signum()
        }
    }
    pub fn typed(&self) -> &str {
        &self.st.typed
    }
    pub fn set_title(&self, t: &str) {
        unsafe { sys::win_title(t.as_ptr(), t.len()) }
    }

    /// Draw the list and read the frame back (0x00RRGGBB rows, top first) without presenting it.
    pub fn capture(&mut self, cv: &Canvas) -> Vec<u32> {
        self.gpu.unbind();
        self.gpu.draw(cv);
        let mut px = vec![0u8; cv.w * cv.h * 4];
        unsafe {
            self.gpu.gl.read_pixels(
                0,
                0,
                cv.w as i32,
                cv.h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut px)),
            )
        }
        (0..cv.h)
            .rev()
            .flat_map(|y| {
                px[y * cv.w * 4..][..cv.w * 4]
                    .chunks(4)
                    .map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The page has focus (stable's `Game.IsActive`).
    pub fn focused(&self) -> bool {
        self.st.focused
    }
    /// The tab is hidden.
    pub fn minimized(&self) -> bool {
        self.st.hidden
    }
    /// The screen's refresh rate in whole Hz (measured by the page), 60 when unknown.
    pub fn refresh_rate(&self) -> f64 {
        if self.refresh > 0.0 {
            self.refresh.round()
        } else {
            60.0
        }
    }
    pub fn monitor_height(&self) -> Option<usize> {
        Some(self.desktop.1 as usize)
    }
    /// GL_MAX_TEXTURE_SIZE (stable's `MaxTextureSize`).
    pub fn max_texture_size(&self) -> i32 {
        unsafe { self.gpu.gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) }
    }

    /// Draw the list, read the frame back as RGB rows (top first), then present.
    pub fn present_captured(&mut self, cv: &Canvas) -> Vec<u8> {
        let mut px = vec![0u8; cv.w * cv.h * 4];
        let (win, (size, at)) = (self.window_size(), self.frame_rect(cv));
        self.gpu.draw_in(cv, win, at, size);
        unsafe {
            self.gpu.gl.read_pixels(
                0,
                0,
                cv.w as i32,
                cv.h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut px)),
            )
        }
        self.gpu.unbind();
        self.swap();
        self.send_text_boxes();
        (0..cv.h)
            .rev()
            .flat_map(|y| {
                px[y * cv.w * 4..][..cv.w * 4]
                    .chunks(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// The tab can't be minimized from inside: no-op.
    pub fn minimize(&self) {}

    /// Draw the list on the GPU and present it.
    pub fn present(&mut self, cv: Canvas) {
        let cv = &self.inset.compose(cv);
        let (win, (size, at)) = (self.window_size(), self.frame_rect(cv));
        self.gpu.draw_in(cv, win, at, size);
        self.gpu.unbind();
        self.swap();
        self.send_text_boxes();
    }

    /// This frame's text boxes to the page, when they changed.
    fn send_text_boxes(&mut self) {
        let boxes: Vec<[f32; 4]> = crate::text_edit::take_text_boxes()
            .into_iter()
            .map(|b| b.rect)
            .collect();
        if boxes != self.text_boxes {
            unsafe { sys::win_text_boxes(boxes.as_ptr().cast(), boxes.len()) };
            self.text_boxes = boxes
        }
    }

    fn swap(&self) {
        unsafe { sys::win_present() }
        if self.force_flush {
            unsafe {
                self.gpu.gl.flush();
                self.gpu.gl.finish()
            }
        }
    }
}

impl State {
    fn event(&mut self, kind: u32, a: f64, b: f64, c: f64) {
        let key = || KEYS.get(a as usize).copied();
        let button = || match a as u32 {
            0 => MouseButton::Left,
            1 => MouseButton::Middle,
            2 => MouseButton::Right,
            3 => MouseButton::Back,
            4 => MouseButton::Forward,
            n => MouseButton::Other(n as u16),
        };
        match kind {
            // the browser's auto-repeat is ignored (stable repeats keys with its own timer); typed text and the text boxes keep it
            KEY_DOWN => {
                if let Some(k) = key() {
                    if b == 0.0 {
                        self.pressed.push(k)
                    }
                    self.keys.insert(k);
                    self.push_edit(k, String::new());
                }
            }
            KEY_UP => {
                if let Some(k) = key() {
                    self.keys.remove(&k);
                }
            }
            // the text a key press typed comes after it (text without one, like an IME's, is its own edit)
            TEXT => {
                if let Some(c) = char::from_u32(a as u32).filter(|c| !c.is_control()) {
                    self.typed.push(c);
                    match self.edits.last_mut() {
                        Some(e) => e.text.push(c),
                        None => self.edits.push(crate::text_edit::Edit {
                            text: c.into(),
                            ..crate::text_edit::Edit::key(crate::text_edit::Key::Text)
                        }),
                    }
                }
            }
            MOVE => self.mouse = (a as f32, b as f32),
            BUTTON_DOWN => {
                let b = button();
                self.buttons.insert(b);
                self.clicked.push(b)
            }
            BUTTON_UP => {
                self.buttons.remove(&button());
            }
            // notches, fractional from touchpads: only whole ones reach the game
            WHEEL => {
                self.wheel_frac += a as f32;
                let n = self.wheel_frac.trunc();
                self.wheel += n;
                self.wheel_frac -= n;
            }
            // the page drops held keys / buttons it won't see released
            FOCUS => {
                self.focused = a != 0.0;
                if !self.focused {
                    self.keys.clear();
                    self.buttons.clear();
                    self.touch = Touch::default()
                }
            }
            INSIDE => {}
            RESIZE => self.size = (a as usize, b as usize),
            // dropped files land in their own folder of the page's storage
            DROP => {
                for e in std::fs::read_dir(format!("/tmp/drop/{}", a as u64))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    self.dropped.push(e.path())
                }
            }
            HIDDEN => self.hidden = a != 0.0,
            FULLSCREEN => self.fullscreen = Some(a != 0.0),
            TOUCH_DOWN | TOUCH_MOVE | TOUCH_UP => {
                self.touch_event(kind, (a as f32, b as f32), c as u32)
            }
            _ => {}
        }
    }
}

include!("../window_shared.rs");
include!("../window_touch.rs");
