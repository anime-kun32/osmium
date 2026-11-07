//! GPU window for the `osmium` binary: winit + glutin (EGL/GLX, OpenGL ES 2.0 context, desktop GL fallback) presenting `draw::Canvas` lists through `gpu::Gpu`.
//! Polled like a game loop (`update` pumps pending events without blocking), so input can be sampled every millisecond.
use crate::{draw::Canvas, gpu::Gpu};
use glutin::{config::ConfigTemplateBuilder, context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version}, display::GetGlDisplay, prelude::*, surface::{Surface, SwapInterval, WindowSurface}};
use glutin_winit::{DisplayBuilder, GlWindow};
use osm_assets::Resources;
use glow::HasContext;
use std::{collections::{HashMap, HashSet}, num::NonZeroU32, time::{Duration, Instant}};
use winit::{application::ApplicationHandler, event::{DeviceEvent, DeviceId, ElementState, MouseScrollDelta, WindowEvent}, event_loop::{ActiveEventLoop, EventLoop}, keyboard::PhysicalKey, platform::pump_events::{EventLoopExtPumpEvents, PumpStatus}, raw_window_handle::HasWindowHandle, window::{CursorGrabMode, Fullscreen, WindowAttributes, WindowId}};
pub use winit::{event::MouseButton, keyboard::KeyCode};

// field order = drop order: context, surface, then the window they belong to
struct Gl { ctx: PossiblyCurrentContext, surface: Surface<WindowSurface>, window: winit::window::Window }

#[derive(Default)]
struct State { attrs: Option<WindowAttributes>, gl: Option<Gl>, glow: Option<glow::Context>, err: Option<String>, closed: bool, close_req: bool, mouse: (f32, f32), buttons: HashSet<MouseButton>, clicked: Vec<MouseButton>, keys: HashSet<KeyCode>, pressed: Vec<KeyCode>,
    /// key repeats (stable's own timer, see `update`), and wheel notches (+ = up) seen by the last `update`
    repeated: Vec<KeyCode>, wheel: f32,
    /// the repeat timer (ms), the last `update`, the window was focused then
    repeat_tick: f64, last_update: Option<std::time::Instant>, was_focused: bool,
    /// files dropped on the window, until taken (`take_dropped`)
    dropped: Vec<std::path::PathBuf>,
    /// touchpad scroll (pixels) not yet worth a whole notch; kept across frames
    wheel_px: f32,
    /// text typed this frame (key presses and repeats with printable text)
    typed: String,
    /// window focus and pointer inside, for `set_mouse_pos`
    focused: bool, inside: bool,
    /// mouse settings; `mouse` is the game cursor, `os` the OS pointer (they differ with raw input)
    input: Input, os: (f32, f32),
    /// Windows: a transparent cursor that stands in for hiding it (see `show_cursor`)
    #[cfg(windows)] blank: Option<winit::window::CustomCursor>,
    /// last raw motion came from an absolute device; `abs_raw`: it set `mouse` itself (AbsoluteToOsuWindow)
    abs: bool, abs_raw: bool,
    /// a relative delta since the last `CursorMoved` (non-X11 absolute detection), our own warp target, take the next OS position as is
    rel_seen: bool, warp: Option<(f32, f32)>, resync: bool,
    /// cursor grab as last applied (None: re-apply, the OS drops it on focus loss)
    grab: Option<bool>,
    /// buttons, keys, wheel and typed text are dropped (`block_input`); the cursor still moves
    blocked: bool,
    /// the GL context to ask for first: GLES 2.0 (stable's compatibility mode, ANGLE) or desktop GL; `gles`: what was created
    want_gles: bool, gles: bool,
    /// Tablet: a pen / touch is down; a contact began since the last update (it counts as held for that update even if already lifted)
    pen: bool, pen_pending: bool,
    #[cfg(target_os = "linux")]
    x11: Option<X11> }

/// Stable's mouse options, set each frame through `Window::set_input`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Input {
    /// RawInput, MouseSpeed, AbsoluteToOsuWindow
    pub raw: bool, pub sens: f32, pub abs_to_window: bool,
    /// ConfineMouse resolved: Always, or Fullscreen while fullscreen
    pub confine: bool,
    /// show the OS pointer over the window (hidden by default: the game draws its own cursor)
    pub os_cursor: bool,
    /// Tablet: pen / touch contact is the left button (stable's stylus handler; platforms that report pens as touches, e.g. Windows Ink)
    pub tablet: bool }
impl Default for Input { fn default() -> Self { Self { raw: false, sens: 1.0, abs_to_window: false, confine: true, os_cursor: false, tablet: false } } }

/// Raw handler maths. Absolute devices: `u` = position on the device (0..1) mapped onto the window, or `p` =
/// the OS (screen-mapped) position in window px, both scaled about the window centre by `sens`.
fn abs_to_window(u: (f32, f32), sens: f32, size: (f32, f32)) -> (f32, f32) { (((u.0 - 0.5) * sens + 0.5) * size.0, ((u.1 - 0.5) * sens + 0.5) * size.1) }
fn abs_screen(p: (f32, f32), sens: f32, size: (f32, f32)) -> (f32, f32) {
    let c = ((size.0 as i32 / 2) as f32, (size.1 as i32 / 2) as f32);
    ((p.0 - c.0) * sens + c.0, (p.1 - c.1) * sens + c.1)
}

/// X11 window properties winit cannot set: opacity as `_NET_WM_WINDOW_OPACITY` (what compositors use; Wayland has no equivalent: no-op there), pre-map fullscreen.
/// Also XInput2 raw motion with its source device: winit's raw events carry only the master pointer, so mice and tablets look alike there.
#[cfg(target_os = "linux")]
struct X11 { conn: x11rb::rust_connection::RustConnection, win: u32, atom: u32,
    /// raw motion selected; per source device its kind; last absolute position (0..1)
    raw: bool, devs: HashMap<u16, Dev>, last: (f64, f64) }

#[cfg(target_os = "linux")]
enum Motion { Rel(f64, f64), Abs(f64, f64) }

/// A raw motion source: relative, absolute with its X/Y ranges, or ignored.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum Dev { Rel, Abs([(f64, f64); 2]), Skip }

#[cfg(target_os = "linux")]
impl X11 {
    fn new(w: &winit::window::Window) -> Option<Self> {
        use winit::raw_window_handle::RawWindowHandle;
        use x11rb::protocol::xproto::ConnectionExt;
        let win = match w.window_handle().ok()?.as_raw() { RawWindowHandle::Xlib(h) => h.window as u32, RawWindowHandle::Xcb(h) => h.window.get(), _ => return None };
        let (conn, _) = x11rb::connect(None).ok()?;
        let atom = conn.intern_atom(false, b"_NET_WM_WINDOW_OPACITY").ok()?.reply().ok()?.atom;
        let raw = Self::select_raw(&conn, win).is_some();
        if rawlog() { eprintln!("rawlog: XI2 raw motion selected: {raw}") }
        Some(Self { conn, win, atom, raw, devs: HashMap::new(), last: (0.5, 0.5) })
    }
    /// The pointer relative to the window (X's last known position; may be outside it).
    fn pointer(&self) -> Option<(f32, f32)> {
        use x11rb::protocol::xproto::ConnectionExt;
        let r = self.conn.query_pointer(self.win).ok()?.reply().ok()?;
        r.same_screen.then_some((r.win_x as f32, r.win_y as f32))
    }
    fn select_raw(conn: &x11rb::rust_connection::RustConnection, win: u32) -> Option<()> {
        use x11rb::protocol::{xinput::{ConnectionExt as _, Device, EventMask, XIEventMask}, xproto::ConnectionExt as _};
        // 2.1+: raw events keep coming while a pointer grab (our confine) is active; 2.0 clients lose them
        conn.xinput_xi_query_version(2, 2).ok()?.reply().ok()?;
        let root = conn.get_geometry(win).ok()?.reply().ok()?.root;
        conn.xinput_xi_select_events(root, &[EventMask { deviceid: Device::ALL_MASTER.into(), mask: vec![XIEventMask::RAW_MOTION] }]).ok()?.check().ok()
    }
    /// Pending raw pointer motion, oldest first.
    fn motion(&mut self) -> Vec<Motion> {
        use x11rb::{connection::Connection, protocol::{Event, xinput::{ConnectionExt as _, DeviceClassData, Fp3232, ValuatorMode}}};
        let fp = |v: &Fp3232| v.integral as f64 + v.frac as f64 / 4294967296.0;
        let mut out = vec![];
        while let Ok(Some(e)) = self.conn.poll_for_event() {
            let Event::XinputRawMotion(e) = e else { continue };
            // values come in mask-bit order; only axes 0 (x) and 1 (y) matter
            let (mut xy, mut n) = ([None; 2], 0);
            for bit in (0..e.valuator_mask.len() * 32).filter(|b| e.valuator_mask[b / 32] >> (b % 32) & 1 != 0) {
                if bit < 2 { xy[bit] = e.axisvalues_raw.get(n).map(fp) }
                n += 1;
            }
            if xy == [None; 2] { continue }
            // shortcut: cached per device id; a replug reusing the id with another kind of device keeps the old mode until restart
            let conn = &self.conn;
            let dev = *self.devs.entry(e.sourceid).or_insert_with(|| {
                let Some(r) = conn.xinput_xi_query_device(e.sourceid).ok().and_then(|c| c.reply().ok()) else { return Dev::Rel };
                // XWayland's `xwayland-pointer` is the compositor's (absolute) pointer position echoed back; the mouse's deltas come raw-only
                // from `xwayland-relative-pointer`, tablets from `xwayland-tablet *`.
                // shortcut: compositors without relative-pointer support give no raw mouse motion at all; upgrade by falling back to CursorMoved
                if r.infos.iter().any(|i| i.name.starts_with(b"xwayland-pointer")) { if rawlog() { eprintln!("rawlog: device {} skipped (xwayland-pointer)", e.sourceid) } return Dev::Skip }
                // XWayland tablets post desktop pixels (`tablet_tool_motion`: surface position + window origin, POINTER_DESKTOP) whatever range
                // they advertise (0..262143), so they are normalized over the desktop like stable's MOUSE_VIRTUAL_DESKTOP.
                // shortcut: the root size is the one at connect time; a later monitor layout change needs a restart
                if r.infos.iter().any(|i| i.name.starts_with(b"xwayland-tablet")) {
                    use x11rb::connection::Connection;
                    let root = &conn.setup().roots[0];
                    return Dev::Abs([(0.0, root.width_in_pixels as f64), (0.0, root.height_in_pixels as f64)]);
                }
                let mut a = [None; 2];
                for c in r.infos.iter().flat_map(|i| &i.classes) {
                    if let DeviceClassData::Valuator(v) = &c.data { if v.number < 2 && v.mode == ValuatorMode::ABSOLUTE && fp(&v.max) > fp(&v.min) { a[v.number as usize] = Some((fp(&v.min), fp(&v.max))) } }
                }
                let d = match a { [Some(x), Some(y)] => Dev::Abs([x, y]), _ => Dev::Rel };
                if rawlog() { eprintln!("rawlog: device {} {:?} = {}", e.sourceid, r.infos.first().map(|i| String::from_utf8_lossy(&i.name).into_owned()), match d { Dev::Abs(_) => "absolute", _ => "relative" }) }
                d
            });
            if rawlog() { eprintln!("rawlog: raw src {} {:?}", e.sourceid, xy) }
            out.push(match dev {
                Dev::Skip => continue,
                Dev::Abs(r) => {
                    let u = |i: usize, last| xy[i].map_or(last, |v: f64| (v - r[i].0) / (r[i].1 - r[i].0));
                    self.last = (u(0, self.last.0), u(1, self.last.1));
                    Motion::Abs(self.last.0, self.last.1)
                }
                Dev::Rel => Motion::Rel(xy[0].unwrap_or(0.0), xy[1].unwrap_or(0.0)),
            });
        }
        out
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
        // hardware first: Windows also lists its GL 1.1 software renderer (GDI Generic, alpha 0), which has no shaders
        let (window, config) = DisplayBuilder::new().with_window_attributes(self.attrs.take()).build(el, ConfigTemplateBuilder::new().with_alpha_size(0).with_transparency(false), |c| c.min_by_key(|c| (!c.hardware_accelerated(), c.alpha_size(), c.num_samples())).expect("no GL config")).map_err(|e| e.to_string())?;
        let window = window.ok_or("no window")?;
        let display = config.display();
        let raw = window.window_handle().ok().map(|h| h.as_raw());
        // stable's renderer runs on desktop GL, or on ANGLE (GLES 2.0) in compatibility mode; either way the other is the fallback
        let gles2 = ContextAttributesBuilder::new().with_context_api(ContextApi::Gles(Some(Version::new(2, 0)))).build(raw);
        // a compatibility profile: stable's GL code has no vertex array objects, which core profiles require
        let desktop = ContextAttributesBuilder::new().with_context_api(ContextApi::OpenGl(Some(Version::new(2, 1)))).with_profile(glutin::context::GlProfile::Compatibility).build(raw);
        let (first, second) = if self.want_gles { (&gles2, &desktop) } else { (&desktop, &gles2) };
        let (ctx, gles) = unsafe { display.create_context(&config, first).map(|c| (c, self.want_gles)).or_else(|_| display.create_context(&config, second).map(|c| (c, !self.want_gles))) }.map_err(|e| e.to_string())?;
        self.gles = gles;
        let surface = unsafe { display.create_window_surface(&config, &window.build_surface_attributes(Default::default()).map_err(|e| e.to_string())?) }.map_err(|e| e.to_string())?;
        let ctx = ctx.make_current(&surface).map_err(|e| e.to_string())?;
        // no vsync: presenting must not block the 1 ms input poll on the same thread
        let _ = surface.set_swap_interval(&ctx, SwapInterval::DontWait);
        self.glow = Some(unsafe { glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s)) });
        #[cfg(windows)] { self.blank = winit::window::CustomCursor::from_rgba(vec![0u8; 4], 1, 1, 0, 0).ok().map(|c| el.create_custom_cursor(c)) }
        self.show_cursor(&window, false);
        // stable's game form starts at Opacity 0; mapped only after that so it never flashes opaque
        #[cfg(target_os = "linux")]
        { self.x11 = X11::new(&window); if let Some(x) = &self.x11 { x.set(0.0); if window.fullscreen().is_some() { x.fullscreen() } } }
        // stable always knows the cursor (it polls the OS position); winit only reports it on motion, so start from the X pointer
        #[cfg(target_os = "linux")]
        if let Some(p) = self.x11.as_ref().and_then(X11::pointer) { (self.mouse, self.os) = (p, p) }
        window.set_visible(true); // mapping is async: the cursor is confined on `Focused`
        self.gl = Some(Gl { window, surface, ctx });
        Ok(())
    }
}

impl State {
    /// winit's Windows confine clips a hidden cursor to the window's centre pixel; stable clips to the client area, so the cursor
    /// is made transparent there instead of hidden.
    fn show_cursor(&self, w: &winit::window::Window, on: bool) {
        #[cfg(windows)]
        if let Some(b) = &self.blank { return if on { w.set_cursor(winit::window::CursorIcon::Default) } else { w.set_cursor(b.clone()) } }
        w.set_cursor_visible(on)
    }
    fn size(&self) -> (f32, f32) { self.gl.as_ref().map_or((0.0, 0.0), |g| { let s = g.window.inner_size(); (s.width as f32, s.height as f32) }) }
    #[cfg(target_os = "linux")]
    fn x11_raw(&self) -> bool { self.x11.as_ref().is_some_and(|x| x.raw) }
    #[cfg(not(target_os = "linux"))]
    fn x11_raw(&self) -> bool { false }
    /// `p` rounded lies at least `margin` px inside the window (stable's client-rect test).
    fn in_window(&self, p: (f32, f32), margin: f32) -> bool {
        let ((w, h), (x, y)) = (self.size(), (p.0.round_ties_even(), p.1.round_ties_even()));
        x >= margin && x < w - margin && y >= margin && y < h - margin
    }
    /// Relative raw input drives the cursor: the game cursor is at least 1 px inside the window. The clamp to [0, size − 1] puts it on the
    /// edge pixel, which ends this, so the cursor can leave the window at the edge.
    fn raw_drives(&self) -> bool { self.input.raw && !self.abs && self.focused && self.inside && self.in_window(self.mouse, 1.0) }
    /// Clip while active, if raw relative input drives the cursor, or per ConfineMouse.
    /// shortcut: the editor exception (`!= OsuModes.Edit`) and the mode-specific gameplay clip (false in osu!) are not ported.
    fn confined(&self) -> bool { self.focused && (self.raw_drives() || self.input.confine) }
    /// stable clamps the raw cursor to the window only while it clips the OS cursor
    fn clamp(&mut self) {
        let (w, h) = self.size();
        if self.confined() { self.mouse = (self.mouse.0.clamp(0.0, (w - 1.0).max(0.0)), self.mouse.1.clamp(0.0, (h - 1.0).max(0.0))) }
    }
    /// A relative raw delta: moves the game cursor by delta × sensitivity while the window is active and the pointer inside.
    fn rel(&mut self, d: (f64, f64)) {
        self.rel_seen = true;
        if !self.input.raw { return }
        (self.abs, self.abs_raw) = (false, false);
        if !self.raw_drives() { return }
        self.mouse = (self.mouse.0 + d.0 as f32 * self.input.sens, self.mouse.1 + d.1 as f32 * self.input.sens);
        self.clamp();
    }
    /// An absolute raw position (0..1 on the device). Without AbsoluteToOsuWindow the screen-mapped OS position (`CursorMoved`) is used instead.
    #[cfg(target_os = "linux")]
    fn abs(&mut self, u: (f64, f64)) {
        if !self.input.raw { return }
        (self.abs, self.abs_raw) = (true, self.input.abs_to_window);
        if !self.focused || !self.input.abs_to_window { return }
        self.mouse = abs_to_window((u.0 as f32, u.1 as f32), self.input.sens, self.size());
        self.clamp();
    }
    fn cursor_moved(&mut self, p: (f32, f32)) {
        if rawlog() { eprintln!("rawlog: CursorMoved {p:?} game {:?} raw {} abs {} focused {} inside {}", self.mouse, self.input.raw, self.abs, self.focused, self.inside) }
        self.os = p;
        let warped = self.warp.take().is_some_and(|w| (w.0 - p.0).abs() < 1.0 && (w.1 - p.1).abs() < 1.0);
        let rel = std::mem::take(&mut self.rel_seen);
        if !self.input.raw || std::mem::take(&mut self.resync) { self.mouse = p; return }
        if warped { return }
        // shortcut: without the X11 source device, a move with no raw delta before it is taken as an absolute device (winit reports only relative motion)
        if !self.x11_raw() && !rel { (self.abs, self.abs_raw) = (true, false) }
        if self.abs { if !self.abs_raw { self.mouse = abs_screen(p, self.input.sens, self.size()); self.clamp() } }
        else if !self.raw_drives() { self.mouse = p }
    }
}

impl ApplicationHandler for State {
    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, ev: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = ev { if rawlog() { eprintln!("rawlog: winit MouseMotion {delta:?} (used: {})", !self.x11_raw()) } if !self.x11_raw() { self.rel(delta) } }
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gl.is_none() && self.err.is_none() { if let Err(e) = self.create(el) { self.err = Some(e) } }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => (self.closed, self.close_req) = (true, true),
            WindowEvent::DroppedFile(p) => self.dropped.push(p),
            // the OS drops the grab when focus leaves; take it back on return (Wayland also needs pointer focus first). The raw cursor
            // restarts from the OS pointer (stable's handler is re-seeded from it).
            WindowEvent::Focused(true) | WindowEvent::CursorEntered { .. } => {
                if matches!(ev, WindowEvent::Focused(_)) { self.focused = true } else { self.inside = true }
                (self.grab, self.resync) = (None, true);
            }
            WindowEvent::Focused(false) => self.focused = false,
            WindowEvent::CursorLeft { .. } => self.inside = false,
            WindowEvent::Resized(s) => if let (Some(gl), Some(w), Some(h)) = (&self.gl, NonZeroU32::new(s.width), NonZeroU32::new(s.height)) { gl.surface.resize(&gl.ctx, w, h) },
            WindowEvent::CursorMoved { position, .. } => self.cursor_moved((position.x as f32, position.y as f32)),
            // touchpads report pixels: ~one notch per 50 px
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(_, y) => self.wheel += y,
                // touchpads send many small pixel deltas; only whole notches reach the game (song select counts any nonzero wheel as one)
                MouseScrollDelta::PixelDelta(p) => {
                    self.wheel_px += p.y as f32;
                    let n = (self.wheel_px / 50.0).trunc();
                    self.wheel += n;
                    self.wheel_px -= n * 50.0;
                }
            },
            WindowEvent::MouseInput { state, button, .. } => { if state == ElementState::Pressed { self.buttons.insert(button); self.clicked.push(button); } else { self.buttons.remove(&button); } }
            WindowEvent::Touch(t) if self.input.tablet => match t.phase {
                winit::event::TouchPhase::Started => { (self.pen, self.pen_pending) = (true, true); self.clicked.push(MouseButton::Left) }
                winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled => self.pen = false,
                winit::event::TouchPhase::Moved => {}
            },
            WindowEvent::KeyboardInput { event, .. } => if let PhysicalKey::Code(k) = event.physical_key {
                if event.state == ElementState::Pressed {
                    if let Some(t) = &event.text { self.typed.extend(t.chars().filter(|c| !c.is_control())) }
                    // the OS's auto-repeat is ignored (stable repeats keys with its own timer); typed text keeps it
                    if !event.repeat { self.pressed.push(k) }
                    self.keys.insert(k);
                } else { self.keys.remove(&k); }
            },
            _ => {}
        }
    }
}

impl State {
    /// Stable's key repeat (its input manager, not the OS): a new press, no keys held or an inactive window put the timer at −120 ms;
    /// while a non-modifier key is held, each update with the timer at ≥ 100 takes 100 off and repeats every held key once, then the
    /// update's elapsed ms are added. So the first repeat comes ~220 ms after the press, then one per 100 ms (at most one per update).
    fn step_repeat(&mut self, now: std::time::Instant) {
        let dt = self.last_update.replace(now).map_or(0.0, |t| (now - t).as_secs_f64() * 1000.0);
        let active = std::mem::replace(&mut self.was_focused, self.focused);
        if !self.pressed.is_empty() || self.keys.is_empty() || !active { self.repeat_tick = -120.0 }
        use KeyCode::*;
        if self.keys.iter().any(|k| !matches!(k, ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight)) {
            if self.repeat_tick >= 100.0 { self.repeat_tick -= 100.0; self.repeated.extend(self.keys.iter().copied()) }
            self.repeat_tick += dt;
        } else { self.repeat_tick = -120.0 }
    }
}

/// `OSM_RAWLOG=1`: log raw input (devices, events, cursor moves, confine changes) to stderr.
fn rawlog() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var_os("OSM_RAWLOG").is_some()) }

/// Keep the cursor inside the window or let it go ("Confine mouse cursor").
/// shortcut: platforms without `Confined` (macOS) stay unconfined; `Locked` would freeze the reported position.
fn confine(w: &winit::window::Window, on: bool) {
    if let Err(e) = w.set_cursor_grab(if on { CursorGrabMode::Confined } else { CursorGrabMode::None }) { eprintln!("cursor confine: {e}") }
}

// drop order: GL objects, window/context, then the event loop (display connection)
pub struct Window { gpu: Gpu, st: State, el: EventLoop<()>,
    /// stable's open fade: opacity and the time of its last 10 ms timer tick, until it reaches 1
    fade_in: Option<(f64, Instant)>,
    /// letterboxing: the game's size and its top-left in the window (None: the game fills the window)
    game: Option<((usize, usize), (i32, i32))>,
    /// the monitor's mode when the window opened (stable's InitialDesktopResolution); glFinish after each swap (ForceFrameFlush)
    desktop: (u32, u32), pub force_flush: bool }

/// How the window shows the game (stable's screen setup): a bordered window with this client size, borderless over the whole monitor,
/// or exclusive fullscreen in this video mode.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Display { Windowed(u32, u32), Borderless, Exclusive(u32, u32) }

impl Window {
    /// `res`: the resource DLLs with stable's shaders. `fullscreen`: borderless on the current monitor (`set_display` changes it later);
    /// `gles`: ask for a GLES 2.0 context first (compatibility mode), else desktop GL.
    pub fn new(title: &str, w: usize, h: usize, fullscreen: bool, gles: bool, res: &[&Resources]) -> Result<Self, String> {
        let mut b = EventLoop::builder();
        // XWayland by default: winit 0.30 has no Wayland tablet support and KWin's pointer emulation does not reach it, so pens only work
        // through X11 (XInput2 core pointer). OSM_WAYLAND=1 opts back into native Wayland.
        #[cfg(target_os = "linux")]
        if std::env::var_os("DISPLAY").is_some() && std::env::var_os("OSM_WAYLAND").is_none() { winit::platform::x11::EventLoopBuilderExtX11::with_x11(&mut b); }
        let mut el = b.build().map_err(|e| e.to_string())?;
        let mut st = State { attrs: Some(WindowAttributes::default().with_visible(false).with_title(title).with_inner_size(winit::dpi::PhysicalSize::new(w as u32, h as u32)).with_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)))), want_gles: gles, ..State::default() };
        while st.gl.is_none() && st.err.is_none() {
            if let PumpStatus::Exit(c) = el.pump_app_events(Some(Duration::from_millis(10)), &mut st) { return Err(format!("event loop exited ({c})")) }
        }
        if let Some(e) = st.err.take() { return Err(e) }
        let gpu = Gpu::new(st.glow.take().unwrap(), res)?;
        let desktop = st.gl.as_ref().and_then(|g| g.window.current_monitor()).map_or((w as u32, h as u32), |m| { let s = m.size(); (s.width, s.height) });
        Ok(Self { gpu, st, el, fade_in: Some((0.0, Instant::now())), game: None, desktop, force_flush: false })
    }

    /// Process pending events (non-blocking); `is_key_pressed` reports presses seen by this call.
    pub fn update(&mut self) {
        self.st.pen_pending = false;
        self.st.pressed.clear();
        self.st.clicked.clear();
        self.st.repeated.clear();
        self.st.typed.clear();
        self.st.wheel = 0.0;
        // raw motion before the window events, so a device switch is known before its `CursorMoved`
        #[cfg(target_os = "linux")]
        for m in self.st.x11.as_mut().map(X11::motion).unwrap_or_default() { match m { Motion::Rel(x, y) => self.st.rel((x, y)), Motion::Abs(u, v) => self.st.abs((u, v)) } }
        if let PumpStatus::Exit(_) = self.el.pump_app_events(Some(Duration::ZERO), &mut self.st) { self.st.closed = true }
        if self.st.blocked {
            let st = &mut self.st;
            (st.pressed.clear(), st.clicked.clear(), st.repeated.clear(), st.typed.clear(), st.buttons.clear(), st.keys.clear());
            (st.pen, st.pen_pending) = (false, false);
            st.wheel = 0.0;
        }
        self.st.step_repeat(std::time::Instant::now());
        // a relative raw cursor that stopped driving (on the edge pixel) while the OS pointer is in the window: the OS pointer is put on
        // it and drives from there, so leaving the window does not jump
        let st = &self.st;
        if st.input.raw && !st.abs && st.focused && st.inside && !st.in_window(st.mouse, 1.0) && st.in_window(st.os, 0.0) && st.os != st.mouse { self.warp(self.st.mouse) }
        let want = self.st.confined();
        if self.st.grab != Some(want) {
            if rawlog() { eprintln!("rawlog: confine {want}") }
            if let Some(g) = &self.st.gl { confine(&g.window, want) }
            self.st.grab = Some(want)
        }
        // A 10 ms WinForms timer adds max(0.01, (1 - opacity) * 0.1) per tick (~320 ms to opaque)
        if let Some((a, last)) = &mut self.fade_in {
            let a0 = *a;
            // missed ticks coalesce into one, like WinForms timers (the startup load does not skip the fade)
            // the timer keeps its own 10 ms schedule (restarting it from the frame that saw the tick slowed the fade to the frame rate)
            let due = last.elapsed().as_millis() / 10;
            if due > 0 { *last += Duration::from_millis(due as u64 * 10); *a = (*a + f64::max(0.01, (1.0 - *a) * 0.1)).min(1.0) }
            let a = *a;
            if a >= 1.0 { self.fade_in = None }
            if a != a0 { self.apply_opacity(a) }
        }
    }

    /// Drop every button / key / wheel / text event from the next `update` on (stable's input handling off); the cursor keeps moving.
    pub fn block_input(&mut self, on: bool) { self.st.blocked = on }

    /// Mouse options for the next `update`s. Leaving raw input puts the game cursor back on the OS pointer.
    pub fn set_input(&mut self, i: Input) {
        if self.st.input.raw && !i.raw { self.st.mouse = self.st.os }
        if self.st.input.os_cursor != i.os_cursor { if let Some(g) = &self.st.gl { self.st.show_cursor(&g.window, i.os_cursor) } }
        self.st.input = i;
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
    /// Files dropped on the window (stable's `DragDrop` handler) since the last call; `push_dropped` queues more.
    pub fn take_dropped(&mut self) -> Vec<std::path::PathBuf> { std::mem::take(&mut self.st.dropped) }
    pub fn push_dropped(&mut self, p: std::path::PathBuf) { self.st.dropped.push(p) }
    /// A close request (X / Alt+F4) not taken yet: clears it and reopens the window, for callers that run stable's exit sequence instead
    /// (stable's close handler cancels FormClosing outside Exit mode).
    pub fn take_close_request(&mut self) -> bool { std::mem::take(&mut self.st.close_req) && { self.st.closed = false; true } }
    /// The game's size: the window's client area, or the letterboxed area within it.
    pub fn get_size(&self) -> (usize, usize) { self.game.map_or_else(|| self.window_size(), |g| g.0) }
    /// The window's client size in px.
    pub fn window_size(&self) -> (usize, usize) { self.st.gl.as_ref().map_or((0, 0), |g| { let s = g.window.inner_size(); (s.width as usize, s.height as usize) }) }
    fn offset(&self) -> (f32, f32) { self.game.map_or((0.0, 0.0), |g| (g.1 .0 as f32, g.1 .1 as f32)) }
    /// Cursor position in game pixels (the window's, less the letterbox offset).
    pub fn get_mouse_pos(&self) -> (f32, f32) { let o = self.offset(); (self.st.mouse.0 - o.0, self.st.mouse.1 - o.1) }
    /// Move the OS cursor (game pixels), only while the window is focused and the cursor inside it.
    /// Wayland refuses to warp the pointer: no-op there.
    pub fn set_mouse_pos(&mut self, p: (f32, f32)) { let o = self.offset(); self.warp((p.0 + o.0, p.1 + o.1)) }

    /// Letterboxing: the game at `size`, its top-left at `at` in the window (None: it fills the window).
    pub fn set_letterbox(&mut self, g: Option<((usize, usize), (i32, i32))>) { self.game = g }
    /// The monitor's resolution when the game started.
    pub fn desktop_size(&self) -> (u32, u32) { self.desktop }
    /// The current monitor's video mode sizes (stable's EnumDisplaySettings list).
    pub fn video_modes(&self) -> Vec<(u32, u32)> {
        self.st.gl.as_ref().and_then(|g| g.window.current_monitor()).map_or(vec![], |m| m.video_modes().map(|v| { let s = v.size(); (s.width, s.height) }).collect())
    }
    /// The context is GLES (stable: running on ANGLE).
    pub fn gles(&self) -> bool { self.st.gles }
    /// A video mode of `size` exists (stable's test-only resolution change).
    pub fn can_change_to(&self, size: (u32, u32)) -> bool { self.video_modes().contains(&size) }

    /// Put the window in `d`. Exclusive picks the mode of that size at the monitor's refresh rate (else the fastest); a size no mode has
    /// falls back to borderless. Windowed is centred on the monitor.
    pub fn set_display(&mut self, d: Display) {
        let Some(g) = &self.st.gl else { return };
        let w = &g.window;
        match d {
            Display::Borderless => { w.set_fullscreen(Some(Fullscreen::Borderless(None))) }
            Display::Exclusive(mw, mh) => {
                let m = w.current_monitor();
                let rate = m.as_ref().and_then(|m| m.refresh_rate_millihertz());
                let mode = m.and_then(|m| m.video_modes().filter(|v| { let s = v.size(); (s.width, s.height) == (mw, mh) }).max_by_key(|v| (Some(v.refresh_rate_millihertz()) == rate, v.refresh_rate_millihertz(), v.bit_depth())));
                w.set_fullscreen(Some(mode.map_or(Fullscreen::Borderless(None), Fullscreen::Exclusive)));
            }
            Display::Windowed(cw, ch) => {
                w.set_fullscreen(None);
                let _ = w.request_inner_size(winit::dpi::PhysicalSize::new(cw, ch));
                if let Some(m) = w.current_monitor() {
                    let (p, s) = (m.position(), m.size());
                    let o = w.outer_size();
                    let (bw, bh) = (o.width.saturating_sub(w.inner_size().width), o.height.saturating_sub(w.inner_size().height));
                    w.set_outer_position(winit::dpi::PhysicalPosition::new(p.x + (s.width as i32 - (cw + bw) as i32) / 2, p.y + (s.height as i32 - (ch + bh) as i32) / 2));
                }
            }
        }
    }

    /// Out of fullscreen, keeping the window where it is (stable leaving exclusive fullscreen when it loses focus). Unlike going
    /// fullscreen (winit's X11 backend then gives the window the input focus), this never takes the focus.
    pub fn leave_fullscreen(&self) { if let Some(g) = &self.st.gl { g.window.set_fullscreen(None) } }

    fn warp(&mut self, p: (f32, f32)) {
        // "inside" is stable's client-rect test of the cursor position, not enter/leave events: a pointer resting on the
        // window as it maps may get no `CursorEntered` until it moves, and the warp was skipped
        let (w, h) = self.st.size();
        let inside = (0.0..w).contains(&self.st.mouse.0) && (0.0..h).contains(&self.st.mouse.1);
        if rawlog() { eprintln!("rawlog: warp to {p:?} focused {} inside {inside} (game cursor {:?})", self.st.focused, self.st.mouse) }
        let Some(g) = self.st.gl.as_ref().filter(|_| self.st.focused && inside) else { return };
        if g.window.set_cursor_position(winit::dpi::PhysicalPosition::new(p.0.round() as f64, p.1.round() as f64)).is_ok() { (self.st.mouse, self.st.warp) = (p, Some(p)) }
    }
    pub fn get_mouse_down(&self, b: MouseButton) -> bool { self.st.buttons.contains(&b) || (b == MouseButton::Left && (self.st.pen || self.st.pen_pending)) }
    /// Held mouse buttons as stable's input bits: 1 = left, 2 = right.
    pub fn mouse_buttons(&self) -> i32 { self.get_mouse_down(MouseButton::Left) as i32 | (self.get_mouse_down(MouseButton::Right) as i32) << 1 }
    pub fn is_key_down(&self, k: KeyCode) -> bool { self.st.keys.contains(&k) }
    /// Mouse button pressed during the last `update`.
    pub fn is_mouse_pressed(&self, b: MouseButton) -> bool { self.st.clicked.contains(&b) }
    pub fn is_key_pressed(&self, k: KeyCode) -> bool { self.st.pressed.contains(&k) }
    /// Auto-repeat events of `k` seen by the last `update`.
    pub fn key_repeats(&self, k: KeyCode) -> usize { self.st.repeated.iter().filter(|&&r| r == k).count() }
    /// Wheel movement since the last `update`, in notches (+ = away from the user).
    pub fn wheel(&self) -> f32 { self.st.wheel }
    pub fn typed(&self) -> &str { &self.st.typed }
    pub fn set_title(&self, t: &str) { if let Some(g) = &self.st.gl { g.window.set_title(t) } }

    /// Draw the list and read the frame back (0x00RRGGBB rows, top first) without presenting it; for comparing against `Canvas::raster`.
    pub fn capture(&mut self, cv: &Canvas) -> Vec<u32> {
        self.gpu.unbind();
        self.gpu.draw(cv);
        let mut px = vec![0u8; cv.w * cv.h * 4];
        unsafe { self.gpu.gl.read_pixels(0, 0, cv.w as i32, cv.h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px))) }
        // shortcut: assert instead of returning alpha; the framebuffer must stay opaque (see `Gpu::tris2`)
        assert!(px.chunks(4).all(|p| p[3] == 255), "framebuffer alpha < 1");
        (0..cv.h).rev().flat_map(|y| px[y * cv.w * 4..][..cv.w * 4].chunks(4).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect::<Vec<_>>()).collect()
    }

    /// The window has focus (stable's `Game.IsActive`).
    pub fn focused(&self) -> bool { self.st.focused }
    /// The window is minimized (false where the platform can't tell).
    pub fn minimized(&self) -> bool { self.st.gl.as_ref().and_then(|g| g.window.is_minimized()).unwrap_or(false) }

    /// The window's monitor refresh rate in whole Hz (stable reads an int), 60 when unknown.
    pub fn refresh_rate(&self) -> f64 {
        self.st.gl.as_ref().and_then(|g| g.window.current_monitor()?.refresh_rate_millihertz()).map_or(60.0, |m| (m as f64 / 1000.0).round())
    }

    /// The window's monitor height in px (a fullscreen window's size before the WM has applied it).
    pub fn monitor_height(&self) -> Option<usize> { self.st.gl.as_ref().and_then(|g| g.window.current_monitor()).map(|m| m.size().height as usize) }

    /// GL_MAX_TEXTURE_SIZE (stable's `MaxTextureSize`).
    pub fn max_texture_size(&self) -> i32 { unsafe { self.gpu.gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) } }

    /// Draw the list, read the frame back as RGB rows (top first), then swap.
    pub fn present_captured(&mut self, cv: &Canvas) -> Vec<u8> {
        let mut px = vec![0u8; cv.w * cv.h * 4];
        let (win, at) = (self.window_size(), self.game.map_or((0, 0), |g| g.1));
        if let Some(g) = &self.st.gl {
            self.gpu.draw_in(cv, win, at);
            unsafe { self.gpu.gl.read_pixels(0, 0, cv.w as i32, cv.h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px))) }
            self.gpu.unbind();
            if let Err(e) = g.surface.swap_buffers(&g.ctx) { eprintln!("swap: {e}") }
            if self.force_flush { unsafe { self.gpu.gl.flush(); self.gpu.gl.finish() } }
        }
        (0..cv.h).rev().flat_map(|y| px[y * cv.w * 4..][..cv.w * 4].chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>()).collect()
    }

    /// Minimize the window.
    pub fn minimize(&self) { if let Some(g) = &self.st.gl { g.window.set_minimized(true) } }

    /// Draw the list on the GPU and swap.
    pub fn present(&mut self, cv: &Canvas) {
        let (win, at) = (self.window_size(), self.game.map_or((0, 0), |g| g.1));
        let Some(g) = &self.st.gl else { return };
        self.gpu.draw_in(cv, win, at);
        self.gpu.unbind();
        if let Err(e) = g.surface.swap_buffers(&g.ctx) { eprintln!("swap: {e}") }
        // ForceFrameFlush ("reduce dropped frames"): glFlush + glFinish after the swap
        if self.force_flush { unsafe { self.gpu.gl.flush(); self.gpu.gl.finish() } }
    }
}

/// XNA `Keys` name (`bindings::KEYS`) ↔ physical key.
const XNA: &[(&str, KeyCode)] = {
    use KeyCode::*;
    &[("A", KeyA), ("B", KeyB), ("C", KeyC), ("D", KeyD), ("E", KeyE), ("F", KeyF), ("G", KeyG), ("H", KeyH), ("I", KeyI), ("J", KeyJ), ("K", KeyK), ("L", KeyL), ("M", KeyM),
    ("N", KeyN), ("O", KeyO), ("P", KeyP), ("Q", KeyQ), ("R", KeyR), ("S", KeyS), ("T", KeyT), ("U", KeyU), ("V", KeyV), ("W", KeyW), ("X", KeyX), ("Y", KeyY), ("Z", KeyZ),
    ("D0", Digit0), ("D1", Digit1), ("D2", Digit2), ("D3", Digit3), ("D4", Digit4), ("D5", Digit5), ("D6", Digit6), ("D7", Digit7), ("D8", Digit8), ("D9", Digit9),
    ("NumPad0", Numpad0), ("NumPad1", Numpad1), ("NumPad2", Numpad2), ("NumPad3", Numpad3), ("NumPad4", Numpad4), ("NumPad5", Numpad5), ("NumPad6", Numpad6),
    ("NumPad7", Numpad7), ("NumPad8", Numpad8), ("NumPad9", Numpad9),
    ("F1", F1), ("F2", F2), ("F3", F3), ("F4", F4), ("F5", F5), ("F6", F6), ("F7", F7), ("F8", F8), ("F9", F9), ("F10", F10), ("F11", F11), ("F12", F12), ("F13", F13), ("F14", F14),
    ("F15", F15), ("F16", F16), ("F17", F17), ("F18", F18), ("F19", F19), ("F20", F20), ("F21", F21), ("F22", F22), ("F23", F23), ("F24", F24),
    ("Escape", Escape), ("Space", Space), ("Enter", Enter), ("Enter", NumpadEnter), ("Tab", Tab), ("Back", Backspace), ("Left", ArrowLeft), ("Right", ArrowRight), ("Up", ArrowUp), ("Down", ArrowDown),
    ("Insert", Insert), ("Delete", Delete), ("Home", Home), ("End", End), ("PageUp", PageUp), ("PageDown", PageDown), ("CapsLock", CapsLock), ("NumLock", NumLock), ("Scroll", ScrollLock),
    ("PrintScreen", PrintScreen), ("Pause", Pause), ("LeftShift", ShiftLeft), ("RightShift", ShiftRight), ("LeftControl", ControlLeft), ("RightControl", ControlRight),
    ("LeftAlt", AltLeft), ("RightAlt", AltRight), ("LeftWindows", SuperLeft), ("RightWindows", SuperRight), ("Apps", ContextMenu),
    ("OemTilde", Backquote), ("OemMinus", Minus), ("OemPlus", Equal), ("OemOpenBrackets", BracketLeft), ("OemCloseBrackets", BracketRight), ("OemPipe", Backslash),
    ("OemSemicolon", Semicolon), ("OemQuotes", Quote), ("OemComma", Comma), ("OemPeriod", Period), ("OemQuestion", Slash), ("OemBackslash", IntlBackslash),
    ("Multiply", NumpadMultiply), ("Add", NumpadAdd), ("Subtract", NumpadSubtract), ("Decimal", NumpadDecimal), ("Divide", NumpadDivide)]
};

/// The XNA name of a physical key (US-layout positions, like XNA's virtual keys on a US layout).
pub fn xna_name(k: KeyCode) -> Option<&'static str> { XNA.iter().find(|x| x.1 == k).map(|x| x.0) }

impl Window {
    /// A binding's key is held (`bindings::Bindings::key`; "" = unbound).
    pub fn is_xna_down(&self, name: &str) -> bool { XNA.iter().any(|&(n, k)| n == name && self.is_key_down(k)) }
    pub fn is_xna_pressed(&self, name: &str) -> bool { XNA.iter().any(|&(n, k)| n == name && self.is_key_pressed(k)) }
    /// Presses + auto-repeats of a binding's key this `update`.
    pub fn xna_hits(&self, name: &str) -> (bool, usize) { XNA.iter().filter(|x| x.0 == name).fold((false, 0), |(p, r), &(_, k)| (p || self.is_key_pressed(k), r + self.key_repeats(k))) }
    /// First key pressed (not repeated) by the last `update`, as its XNA name.
    pub fn first_xna_pressed(&self) -> Option<&'static str> { self.st.pressed.iter().find_map(|&k| xna_name(k)) }
}

#[test]
fn raw_absolute_maps() {
    // sens 1: device corners = window corners, screen positions unchanged; sens 2 doubles the distance from the centre
    assert_eq!(abs_to_window((0.0, 1.0), 1.0, (800.0, 600.0)), (0.0, 600.0));
    assert_eq!(abs_to_window((0.75, 0.5), 2.0, (800.0, 600.0)), (800.0, 300.0));
    assert_eq!(abs_screen((10.0, 20.0), 1.0, (801.0, 600.0)), (10.0, 20.0));
    assert_eq!(abs_screen((500.0, 300.0), 2.0, (800.0, 600.0)), (600.0, 300.0));
}

#[test]
fn xna_table_covers_bindings() {
    for k in crate::bindings::KEYS { assert!(XNA.iter().any(|x| x.0 == *k), "{k}") }
    for (_, _, d) in crate::bindings::LIST { assert!(d.is_empty() || crate::bindings::KEYS.contains(&d), "{d}") }
}

#[cfg(test)]
mod repeat_tests {
    use super::*;

    #[test]
    fn keys_repeat_on_stables_timer() {
        let mut st = State { focused: true, ..Default::default() };
        let t0 = std::time::Instant::now();
        let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
        st.step_repeat(at(0));
        // Down pressed at 16 ms and held for a second, 60 updates a second
        let mut times = vec![];
        for i in 1..=63u64 {
            st.repeated.clear();
            st.pressed.clear();
            if i == 1 { st.pressed.push(KeyCode::ArrowDown); st.keys.insert(KeyCode::ArrowDown); }
            st.step_repeat(at(i * 16));
            if st.repeated.contains(&KeyCode::ArrowDown) { times.push(i * 16) }
        }
        // first ~220 ms after the press, then every ~100 ms (on 16 ms updates)
        assert_eq!(times.first(), Some(&240));
        assert!(times.windows(2).all(|w| (96..=112).contains(&(w[1] - w[0]))), "{times:?}");
        assert_eq!(times.len(), 8);
        // a modifier alone doesn't repeat
        st.keys.clear();
        st.keys.insert(KeyCode::ShiftLeft);
        for i in 64..100u64 { st.repeated.clear(); st.step_repeat(at(i * 16)); assert!(st.repeated.is_empty()) }
    }
}
