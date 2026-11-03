//! GPU window for the `osu` binary: winit + glutin (EGL/GLX, OpenGL ES 2.0 context, desktop GL fallback) presenting `draw::Canvas` lists through `gpu::Gpu`.
//! Polled like a game loop (`update` pumps pending events without blocking), so input can be sampled every millisecond.
use crate::{draw::Canvas, gpu::Gpu};
use glutin::{config::ConfigTemplateBuilder, context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version}, display::GetGlDisplay, prelude::*, surface::{Surface, SwapInterval, WindowSurface}};
use glutin_winit::{DisplayBuilder, GlWindow};
use osu_assets::Resources;
use glow::HasContext;
use std::{collections::HashSet, num::NonZeroU32, time::{Duration, Instant}};
use winit::{application::ApplicationHandler, event::{ElementState, MouseScrollDelta, WindowEvent}, event_loop::{ActiveEventLoop, EventLoop}, keyboard::PhysicalKey, platform::pump_events::{EventLoopExtPumpEvents, PumpStatus}, raw_window_handle::HasWindowHandle, window::{CursorGrabMode, Fullscreen, WindowAttributes, WindowId}};
pub use winit::{event::MouseButton, keyboard::KeyCode};

// field order = drop order: context, surface, then the window they belong to
struct Gl { ctx: PossiblyCurrentContext, surface: Surface<WindowSurface>, window: winit::window::Window }

#[derive(Default)]
struct State { attrs: Option<WindowAttributes>, gl: Option<Gl>, glow: Option<glow::Context>, err: Option<String>, closed: bool, mouse: (f32, f32), buttons: HashSet<MouseButton>, keys: HashSet<KeyCode>, pressed: Vec<KeyCode>,
    /// auto-repeat presses (held keys), and wheel notches (+ = up) seen by the last `update`
    repeated: Vec<KeyCode>, wheel: f32,
    /// text typed this frame (key presses and repeats with printable text)
    typed: String,
    #[cfg(target_os = "linux")]
    x11: Option<X11Opacity> }

/// X11 window properties winit cannot set: opacity as `_NET_WM_WINDOW_OPACITY` (what compositors use; Wayland has no equivalent: no-op there), pre-map fullscreen.
#[cfg(target_os = "linux")]
struct X11Opacity { conn: x11rb::rust_connection::RustConnection, win: u32, atom: u32 }

#[cfg(target_os = "linux")]
impl X11Opacity {
    fn new(w: &winit::window::Window) -> Option<Self> {
        use winit::raw_window_handle::RawWindowHandle;
        use x11rb::protocol::xproto::ConnectionExt;
        let win = match w.window_handle().ok()?.as_raw() { RawWindowHandle::Xlib(h) => h.window as u32, RawWindowHandle::Xcb(h) => h.window.get(), _ => return None };
        let (conn, _) = x11rb::connect(None).ok()?;
        let atom = conn.intern_atom(false, b"_NET_WM_WINDOW_OPACITY").ok()?.reply().ok()?.atom;
        Some(Self { conn, win, atom })
    }
    fn set(&self, a: f64) {
        use x11rb::{connection::Connection, protocol::xproto::{AtomEnum, ConnectionExt, PropMode}, wrapper::ConnectionExt as _};
        // fully opaque = no property, so the compositor can unredirect fullscreen again
        let _ = if a >= 1.0 { self.conn.delete_property(self.win, self.atom).map(drop) } else { self.conn.change_property32(PropMode::REPLACE, self.win, self.atom, AtomEnum::CARDINAL, &[(a.max(0.0) * u32::MAX as f64) as u32]).map(drop) };
        let _ = self.conn.flush();
    }
    /// Pre-map `_NET_WM_STATE_FULLSCREEN`: the window is created hidden (for the fade), and WMs ignore winit's fullscreen request to unmapped windows.
    fn fullscreen(&self) {
        use x11rb::{connection::Connection, protocol::xproto::{AtomEnum, ConnectionExt, PropMode}, wrapper::ConnectionExt as _};
        let atom = |n: &[u8]| self.conn.intern_atom(false, n).ok()?.reply().ok().map(|r| r.atom);
        if let (Some(state), Some(fs)) = (atom(b"_NET_WM_STATE"), atom(b"_NET_WM_STATE_FULLSCREEN")) {
            let _ = self.conn.change_property32(PropMode::REPLACE, self.win, state, AtomEnum::ATOM, &[fs]);
            let _ = self.conn.flush();
        }
    }
}

impl State {
    fn create(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let (window, config) = DisplayBuilder::new().with_window_attributes(self.attrs.take()).build(el, ConfigTemplateBuilder::new().with_alpha_size(0).with_transparency(false), |c| c.min_by_key(|c| (c.alpha_size(), c.num_samples())).expect("no GL config")).map_err(|e| e.to_string())?;
        let window = window.ok_or("no window")?;
        let display = config.display();
        let raw = window.window_handle().ok().map(|h| h.as_raw());
        let gles2 = ContextAttributesBuilder::new().with_context_api(ContextApi::Gles(Some(Version::new(2, 0)))).build(raw);
        let ctx = unsafe { display.create_context(&config, &gles2).or_else(|_| display.create_context(&config, &ContextAttributesBuilder::new().build(raw))) }.map_err(|e| e.to_string())?;
        let surface = unsafe { display.create_window_surface(&config, &window.build_surface_attributes(Default::default()).map_err(|e| e.to_string())?) }.map_err(|e| e.to_string())?;
        let ctx = ctx.make_current(&surface).map_err(|e| e.to_string())?;
        // no vsync: presenting must not block the 1 ms input poll on the same thread
        let _ = surface.set_swap_interval(&ctx, SwapInterval::DontWait);
        self.glow = Some(unsafe { glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s)) });
        window.set_cursor_visible(false);
        // stable's game form starts at Opacity 0; mapped only after that so it never flashes opaque
        #[cfg(target_os = "linux")]
        { self.x11 = X11Opacity::new(&window); if let Some(x) = &self.x11 { x.set(0.0); if window.fullscreen().is_some() { x.fullscreen() } } }
        window.set_visible(true); // mapping is async: the cursor is confined on `Focused`
        self.gl = Some(Gl { window, surface, ctx });
        Ok(())
    }
}

impl ApplicationHandler for State {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gl.is_none() && self.err.is_none() { if let Err(e) = self.create(el) { self.err = Some(e) } }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => self.closed = true,
            // the OS drops the grab when focus leaves; take it back on return (Wayland also needs pointer focus first)
            WindowEvent::Focused(true) | WindowEvent::CursorEntered { .. } => if let Some(g) = &self.gl { confine(&g.window) },
            WindowEvent::Resized(s) => if let (Some(gl), Some(w), Some(h)) = (&self.gl, NonZeroU32::new(s.width), NonZeroU32::new(s.height)) { gl.surface.resize(&gl.ctx, w, h) },
            WindowEvent::CursorMoved { position, .. } => self.mouse = (position.x as f32, position.y as f32),
            // touchpads report pixels: ~one notch per 50 px
            WindowEvent::MouseWheel { delta, .. } => self.wheel += match delta { MouseScrollDelta::LineDelta(_, y) => y, MouseScrollDelta::PixelDelta(p) => p.y as f32 / 50.0 },
            WindowEvent::MouseInput { state, button, .. } => { if state == ElementState::Pressed { self.buttons.insert(button); } else { self.buttons.remove(&button); } }
            WindowEvent::KeyboardInput { event, .. } => if let PhysicalKey::Code(k) = event.physical_key {
                if event.state == ElementState::Pressed {
                    if let Some(t) = &event.text { self.typed.extend(t.chars().filter(|c| !c.is_control())) }
                    if event.repeat { self.repeated.push(k) } else {
                        self.pressed.push(k);
                        // F11 toggles borderless fullscreen
                        if k == KeyCode::F11 { if let Some(g) = &self.gl { g.window.set_fullscreen(if g.window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) }) } }
                    }
                    self.keys.insert(k);
                } else { self.keys.remove(&k); }
            },
            _ => {}
        }
    }
}

/// Keep the cursor inside the window, like stable's "Confine mouse cursor" (stable defaults to fullscreen-only; here always).
/// shortcut: platforms without `Confined` (macOS) stay unconfined; `Locked` would freeze the reported position.
fn confine(w: &winit::window::Window) { if let Err(e) = w.set_cursor_grab(CursorGrabMode::Confined) { eprintln!("cursor confine: {e}") } }

// drop order: GL objects, window/context, then the event loop (display connection)
pub struct Window { gpu: Gpu, st: State, el: EventLoop<()>,
    /// stable's open fade: opacity and the time of its last 10 ms timer tick, until it reaches 1
    fade_in: Option<(f64, Instant)> }

impl Window {
    /// `res`: the resource DLLs with stable's shaders. `fullscreen`: borderless on the current monitor (stable's exclusive mode change is not ported).
    pub fn new(title: &str, w: usize, h: usize, fullscreen: bool, res: &[&Resources]) -> Result<Self, String> {
        let mut b = EventLoop::builder();
        // XWayland by default: winit 0.30 has no Wayland tablet support and KWin's pointer emulation does not reach it, so pens only work
        // through X11 (XInput2 core pointer). OSU_WAYLAND=1 opts back into native Wayland.
        #[cfg(target_os = "linux")]
        if std::env::var_os("DISPLAY").is_some() && std::env::var_os("OSU_WAYLAND").is_none() { winit::platform::x11::EventLoopBuilderExtX11::with_x11(&mut b); }
        let mut el = b.build().map_err(|e| e.to_string())?;
        let mut st = State { attrs: Some(WindowAttributes::default().with_visible(false).with_title(title).with_inner_size(winit::dpi::PhysicalSize::new(w as u32, h as u32)).with_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)))), ..State::default() };
        while st.gl.is_none() && st.err.is_none() {
            if let PumpStatus::Exit(c) = el.pump_app_events(Some(Duration::from_millis(10)), &mut st) { return Err(format!("event loop exited ({c})")) }
        }
        if let Some(e) = st.err.take() { return Err(e) }
        let gpu = Gpu::new(st.glow.take().unwrap(), res)?;
        Ok(Self { gpu, st, el, fade_in: Some((0.0, Instant::now())) })
    }

    /// Process pending events (non-blocking); `is_key_pressed` reports presses seen by this call.
    pub fn update(&mut self) {
        self.st.pressed.clear();
        self.st.repeated.clear();
        self.st.typed.clear();
        self.st.wheel = 0.0;
        if let PumpStatus::Exit(_) = self.el.pump_app_events(Some(Duration::ZERO), &mut self.st) { self.st.closed = true }
        // A 10 ms WinForms timer adds max(0.01, (1 - opacity) * 0.1) per tick (~320 ms to opaque)
        if let Some((a, last)) = &mut self.fade_in {
            let a0 = *a;
            // missed ticks coalesce into one, like WinForms timers (the startup load does not skip the fade)
            if last.elapsed() >= Duration::from_millis(10) { *last = Instant::now(); *a = (*a + f64::max(0.01, (1.0 - *a) * 0.1)).min(1.0) }
            let a = *a;
            if a >= 1.0 { self.fade_in = None }
            if a != a0 { self.apply_opacity(a) }
        }
    }

    /// Window opacity (0..1, X11 only); stops the opening fade.
    pub fn set_opacity(&mut self, a: f64) { self.fade_in = None; self.apply_opacity(a) }

    fn apply_opacity(&self, a: f64) {
        #[cfg(target_os = "linux")]
        if let Some(x) = &self.st.x11 { x.set(a) }
        #[cfg(not(target_os = "linux"))]
        let _ = a;
    }

    pub fn is_open(&self) -> bool { !self.st.closed }
    pub fn get_size(&self) -> (usize, usize) { self.st.gl.as_ref().map_or((0, 0), |g| { let s = g.window.inner_size(); (s.width as usize, s.height as usize) }) }
    /// Cursor position in window pixels.
    pub fn get_mouse_pos(&self) -> (f32, f32) { self.st.mouse }
    pub fn get_mouse_down(&self, b: MouseButton) -> bool { self.st.buttons.contains(&b) }
    /// Held mouse buttons as stable's input bits: 1 = left, 2 = right.
    pub fn mouse_buttons(&self) -> i32 { self.get_mouse_down(MouseButton::Left) as i32 | (self.get_mouse_down(MouseButton::Right) as i32) << 1 }
    pub fn is_key_down(&self, k: KeyCode) -> bool { self.st.keys.contains(&k) }
    pub fn is_key_pressed(&self, k: KeyCode) -> bool { self.st.pressed.contains(&k) }
    /// Auto-repeat events of `k` seen by the last `update`.
    pub fn key_repeats(&self, k: KeyCode) -> usize { self.st.repeated.iter().filter(|&&r| r == k).count() }
    /// Wheel movement since the last `update`, in notches (+ = away from the user).
    pub fn wheel(&self) -> f32 { self.st.wheel }
    pub fn typed(&self) -> &str { &self.st.typed }
    pub fn set_title(&self, t: &str) { if let Some(g) = &self.st.gl { g.window.set_title(t) } }

    /// Draw the list and read the frame back (0x00RRGGBB rows, top first) without presenting it; for comparing against `Canvas::raster`.
    pub fn capture(&mut self, cv: &Canvas) -> Vec<u32> {
        self.gpu.draw(cv);
        let mut px = vec![0u8; cv.w * cv.h * 4];
        unsafe { self.gpu.gl.read_pixels(0, 0, cv.w as i32, cv.h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px))) }
        // shortcut: assert instead of returning alpha; the framebuffer must stay opaque (see `Gpu::tris2`)
        assert!(px.chunks(4).all(|p| p[3] == 255), "framebuffer alpha < 1");
        (0..cv.h).rev().flat_map(|y| px[y * cv.w * 4..][..cv.w * 4].chunks(4).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect::<Vec<_>>()).collect()
    }

    /// Draw the list on the GPU and swap.
    pub fn present(&mut self, cv: &Canvas) {
        let Some(g) = &self.st.gl else { return };
        self.gpu.draw(cv);
        if let Err(e) = g.surface.swap_buffers(&g.ctx) { eprintln!("swap: {e}") }
    }
}
