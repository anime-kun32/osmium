//! GPU window for `osu-play`: winit + glutin (EGL/GLX, OpenGL ES 2.0 context, desktop GL fallback) presenting `draw::Canvas` lists through `gpu::Gpu`.
//! Polled like a game loop (`update` pumps pending events without blocking), so input can be sampled every millisecond.
use crate::{draw::Canvas, gpu::Gpu};
use glutin::{config::ConfigTemplateBuilder, context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version}, display::GetGlDisplay, prelude::*, surface::{Surface, SwapInterval, WindowSurface}};
use glutin_winit::{DisplayBuilder, GlWindow};
use osu_assets::Resources;
use glow::HasContext;
use std::{collections::HashSet, num::NonZeroU32, time::Duration};
use winit::{application::ApplicationHandler, event::{ElementState, WindowEvent}, event_loop::{ActiveEventLoop, EventLoop}, keyboard::PhysicalKey, platform::pump_events::{EventLoopExtPumpEvents, PumpStatus}, raw_window_handle::HasWindowHandle, window::{WindowAttributes, WindowId}};
pub use winit::{event::MouseButton, keyboard::KeyCode};

// field order = drop order: context, surface, then the window they belong to
struct Gl { ctx: PossiblyCurrentContext, surface: Surface<WindowSurface>, window: winit::window::Window }

#[derive(Default)]
struct State { attrs: Option<WindowAttributes>, gl: Option<Gl>, glow: Option<glow::Context>, err: Option<String>, closed: bool, mouse: (f32, f32), buttons: HashSet<MouseButton>, keys: HashSet<KeyCode>, pressed: Vec<KeyCode> }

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
            WindowEvent::Resized(s) => if let (Some(gl), Some(w), Some(h)) = (&self.gl, NonZeroU32::new(s.width), NonZeroU32::new(s.height)) { gl.surface.resize(&gl.ctx, w, h) },
            WindowEvent::CursorMoved { position, .. } => self.mouse = (position.x as f32, position.y as f32),
            WindowEvent::MouseInput { state, button, .. } => { if state == ElementState::Pressed { self.buttons.insert(button); } else { self.buttons.remove(&button); } }
            WindowEvent::KeyboardInput { event, .. } => if let PhysicalKey::Code(k) = event.physical_key {
                if event.state == ElementState::Pressed { if !event.repeat { self.pressed.push(k) } self.keys.insert(k); } else { self.keys.remove(&k); }
            },
            _ => {}
        }
    }
}

// drop order: GL objects, window/context, then the event loop (display connection)
pub struct Window { gpu: Gpu, st: State, el: EventLoop<()> }

impl Window {
    /// `res`: the resource DLLs with stable's shaders.
    pub fn new(title: &str, w: usize, h: usize, res: &[&Resources]) -> Result<Self, String> {
        let mut el = EventLoop::new().map_err(|e| e.to_string())?;
        let mut st = State { attrs: Some(WindowAttributes::default().with_title(title).with_inner_size(winit::dpi::PhysicalSize::new(w as u32, h as u32))), ..State::default() };
        while st.gl.is_none() && st.err.is_none() {
            if let PumpStatus::Exit(c) = el.pump_app_events(Some(Duration::from_millis(10)), &mut st) { return Err(format!("event loop exited ({c})")) }
        }
        if let Some(e) = st.err.take() { return Err(e) }
        let gpu = Gpu::new(st.glow.take().unwrap(), res)?;
        Ok(Self { gpu, st, el })
    }

    /// Process pending events (non-blocking); `is_key_pressed` reports presses seen by this call.
    pub fn update(&mut self) {
        self.st.pressed.clear();
        if let PumpStatus::Exit(_) = self.el.pump_app_events(Some(Duration::ZERO), &mut self.st) { self.st.closed = true }
    }

    pub fn is_open(&self) -> bool { !self.st.closed }
    pub fn get_size(&self) -> (usize, usize) { self.st.gl.as_ref().map_or((0, 0), |g| { let s = g.window.inner_size(); (s.width as usize, s.height as usize) }) }
    /// Cursor position in window pixels.
    pub fn get_mouse_pos(&self) -> (f32, f32) { self.st.mouse }
    pub fn get_mouse_down(&self, b: MouseButton) -> bool { self.st.buttons.contains(&b) }
    pub fn is_key_down(&self, k: KeyCode) -> bool { self.st.keys.contains(&k) }
    pub fn is_key_pressed(&self, k: KeyCode) -> bool { self.st.pressed.contains(&k) }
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
