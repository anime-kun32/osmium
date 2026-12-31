//! GPU window for the `osmium` binary: winit + glutin (EGL/GLX, OpenGL ES 2.0 context, desktop GL fallback) presenting `draw::Canvas` lists through `gpu::Gpu`.
//! Polled like a game loop (`update` pumps pending events without blocking), so input can be sampled every millisecond.
//!
//! Threads (the "Threading mode" option, as in lazer). Single-threaded: events, the game and GL all on the thread that made the window.
//! Multi-threaded: that thread only runs the event loop (`pump_until`, the input thread), the game runs on another one (the update
//! thread, which owns the `Window`) and GL on a third (`Window::start_draw_thread`), which draws the newest frame handed to `present`.
use crate::{draw::Canvas, gpu::Gpu};
use glow::HasContext;
use glutin::{
    config::ConfigTemplateBuilder,
    context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version},
    display::GetGlDisplay,
    prelude::*,
    surface::{Surface, SwapInterval, WindowSurface},
};
use glutin_winit::{DisplayBuilder, GlWindow};
use osm_assets::Resources;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    sync::{mpsc, Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, ElementState, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::PhysicalKey,
    platform::pump_events::{EventLoopExtPumpEvents, PumpStatus},
    raw_window_handle::HasWindowHandle,
    window::{CursorGrabMode, Fullscreen, WindowAttributes, WindowId},
};
pub use winit::{event::MouseButton, keyboard::KeyCode};

/// Android: the app's activity, handed over by the app's entry point before the game starts (the event loop is built on it).
#[cfg(target_os = "android")]
pub static ANDROID_APP: std::sync::OnceLock<winit::platform::android::activity::AndroidApp> =
    std::sync::OnceLock::new();

// shortcut: no clipboard on Android (copies are dropped, pastes are empty); go through the activity's ClipboardManager over JNI when wanted
#[cfg(target_os = "android")]
mod arboard {
    pub struct Clipboard;
    impl Clipboard {
        pub fn new() -> Result<Self, &'static str> {
            Err("none on Android")
        }
        pub fn get_text(&mut self) -> Result<String, ()> {
            Err(())
        }
        pub fn set_text(&mut self, _: String) -> Result<(), ()> {
            Ok(())
        }
    }
}

/// The OS window, shared by the threads (winit's window can be used from any of them).
#[derive(Clone)]
struct Gl {
    window: Arc<winit::window::Window>,
    /// Windows: a transparent cursor that stands in for hiding it (see `show_cursor`)
    #[cfg(windows)]
    blank: Option<winit::window::CustomCursor>,
}

impl Gl {
    /// winit's Windows confine clips a hidden cursor to the window's centre pixel; stable clips to the client area, so the cursor
    /// is made transparent there instead of hidden.
    fn show_cursor(&self, on: bool) {
        #[cfg(windows)]
        if let Some(b) = &self.blank {
            return if on {
                self.window.set_cursor(winit::window::CursorIcon::Default)
            } else {
                self.window.set_cursor(b.clone())
            };
        }
        self.window.set_cursor_visible(on)
    }
    /// WinForms' Form.Opacity: a layered window with a constant alpha of (byte)(a * 255); fully opaque drops the layered style again.
    #[cfg(windows)]
    fn opacity(&self, a: f64) {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        #[link(name = "user32")]
        extern "system" {
            fn GetWindowLongPtrW(h: isize, i: i32) -> isize;
            fn SetWindowLongPtrW(h: isize, i: i32, v: isize) -> isize;
            fn SetLayeredWindowAttributes(h: isize, key: u32, alpha: u8, flags: u32) -> i32;
        }
        const GWL_EXSTYLE: i32 = -20;
        const WS_EX_LAYERED: isize = 0x80000;
        let Some(h) = self
            .window
            .window_handle()
            .ok()
            .and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
                _ => None,
            })
        else {
            return;
        };
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            if a >= 1.0 {
                if ex & WS_EX_LAYERED != 0 {
                    SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !WS_EX_LAYERED);
                }
                return;
            }
            if ex & WS_EX_LAYERED == 0 {
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_LAYERED);
            }
            // LWA_ALPHA
            SetLayeredWindowAttributes(h, 0, (a.max(0.0) * 255.0) as u8, 2);
        }
    }
}

/// GL things on their way from the thread that made them to the one that uses them: a context is handed over only while it is current
/// nowhere, and its objects (`Gpu`) go with it.
struct Parked<T>(T);
unsafe impl<T> Send for Parked<T> {}

#[derive(Default)]
struct State {
    attrs: Option<WindowAttributes>,
    gl: Option<Gl>,
    /// the new window's context (current on the thread that made it), surface and GL functions, until `Window::open` takes them
    made: Option<
        Parked<(
            PossiblyCurrentContext,
            Surface<WindowSurface>,
            glow::Context,
        )>,
    >,
    /// Android: the GL config, for the surfaces of later windows
    #[cfg(target_os = "android")]
    config: Option<glutin::config::Config>,
    err: Option<String>,
    closed: bool,
    close_req: bool,
    mouse: (f32, f32),
    buttons: HashSet<MouseButton>,
    clicked: Vec<MouseButton>,
    keys: HashSet<KeyCode>,
    pressed: Vec<KeyCode>,
    /// key repeats (stable's own timer, see `update`), and wheel notches (+ = up) seen by the last `update`
    repeated: Vec<KeyCode>,
    wheel: f32,
    /// layout remaps of punctuation keys (`layout_key`), and the code each held physical key was pressed as (its release ends that)
    swaps: HashMap<KeyCode, KeyCode>,
    held_as: HashMap<KeyCode, KeyCode>,
    /// the repeat timer (ms), the last `update`, the window was focused then
    repeat_tick: f64,
    last_update: Option<std::time::Instant>,
    was_focused: bool,
    /// files dropped on the window, until taken (`take_dropped`)
    dropped: Vec<std::path::PathBuf>,
    /// touchpad scroll (pixels) not yet worth a whole notch; kept across frames
    wheel_px: f32,
    /// text typed this frame (key presses and repeats with printable text); key presses and repeats for the text boxes
    typed: String,
    edits: Vec<crate::text_edit::Edit>,
    /// the system clipboard, opened on first use (X11 serves copied text only while it is open)
    clipboard: Option<arboard::Clipboard>,
    /// window focus and pointer inside, for `set_mouse_pos`
    focused: bool,
    inside: bool,
    /// mouse settings; `mouse` is the game cursor, `os` the OS pointer (they differ with raw input)
    input: Input,
    os: (f32, f32),
    /// last raw motion came from an absolute device; `abs_raw`: it set `mouse` itself (AbsoluteToOsuWindow)
    abs: bool,
    abs_raw: bool,
    /// a relative delta since the last `CursorMoved` (non-X11 absolute detection), our own warp target (and when it was asked for),
    /// take the next OS position as is
    rel_seen: bool,
    warp: Option<((f32, f32), Instant)>,
    resync: bool,
    /// the raw cursor stopped on the edge pixel and the OS pointer has been put on it (or that failed): the OS pointer drives now
    handed_off: bool,
    #[cfg(test)]
    test_size: (f32, f32),
    /// cursor grab as last applied: the clip rect in window px, or none (None: re-apply, the OS drops it on focus loss)
    grab: Option<Option<Area>>,
    /// the clip area that is kept by warping the pointer back into it (see `apply_confine`)
    soft_clip: Option<Area>,
    /// buttons, keys, wheel and typed text are dropped (`block_input`); the cursor still moves
    blocked: bool,
    /// the GL context to ask for first: GLES 2.0 (stable's compatibility mode, ANGLE) or desktop GL; `gles`: what was created
    want_gles: bool,
    gles: bool,
    /// HDR output asked for, and whether the window got it (a half-float surface the compositor takes as scRGB)
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    want_hdr: bool,
    hdr: bool,
    /// the window could show HDR (a colour-managed native Wayland compositor taking scRGB, and float EGL configs), asked for or not
    hdr_possible: bool,
    /// Tablet: a pen / touch is down; a contact began since the last update (it counts as held for that update even if already lifted)
    pen: bool,
    pen_pending: bool,
    /// Wayland: where the pen over the window is (window px) and its last step
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pen_at: Option<((f32, f32), (f32, f32))>,
    #[cfg(target_os = "linux")]
    x11: Option<X11>,
    /// the last focus-out was only an X11 keyboard grab (until the next real key event): the focus-in's synthetic presses are skipped
    grab_focus: bool,
    #[cfg(target_os = "linux")]
    wl: Option<crate::wayland::Wl>,
    /// window px per game px while a video mode is emulated (see `Window::mode`)
    mode_scale: Option<(f32, f32)>,
    /// the letterboxed game area in the window (None: the whole window), stable's viewport (`ClientBounds`)
    letterbox: Option<Area>,
    /// a fixed-size window's client size, put back whenever the compositor resizes it (some window managers, e.g. tiling ones, resize a window past its max size)
    fixed: Option<(u32, u32)>,
    /// a windowed size asked for while leaving fullscreen: the compositor's leave-fullscreen resize brings back the size from before
    /// fullscreen (Wayland), so it is asked for again once that resize arrives
    windowed_size: Option<(u32, u32)>,
    /// Android: the app is in the background (its window, and so the GL surface, is gone); it came back with a new window since the
    /// last frame (the GL side makes a surface for it)
    #[cfg(target_os = "android")]
    suspended: bool,
    #[cfg(target_os = "android")]
    new_surface: bool,
    /// Android: the event loop came from an earlier window, so this one is made without waiting for `resumed`
    #[cfg(target_os = "android")]
    took_over: bool,
    /// touch screen fingers (stable's touch handler, osmium's touch aiming) and the last touch event: the mouse events an OS makes up
    /// from touches (Windows, X11's first finger) are ignored for a moment after one
    touch: Touch,
    touched: Option<Instant>,
    /// Android: the text boxes on screen (a tap on one brings up the keyboard)
    #[cfg(target_os = "android")]
    text_boxes: Vec<[f32; 4]>,
    /// Android: the window's size, kept from its resize events: winit asks the native window each time, a call into the system's
    /// compositor (Android 5: the game loop spent most of its time there, down to ~40 polls a second)
    #[cfg(target_os = "android")]
    size_px: (u32, u32),
    /// Android: the size the window's buffers are made at (an emulated video mode; None: the screen's), see `android_buffers`
    #[cfg(target_os = "android")]
    buffers: Option<(usize, usize)>,
    /// the native menu bar to show (None: none), until the event loop's thread takes it; its items picked since the last call
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    menu_want: Option<Option<Vec<crate::menubar::Item>>>,
    menu_clicks: Vec<u32>,
}

/// A rectangle of the window in window px (the game's area).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Area {
    at: (f32, f32),
    size: (f32, f32),
}
impl Area {
    fn to_local(self, p: (f32, f32)) -> (f32, f32) {
        (p.0 - self.at.0, p.1 - self.at.1)
    }
    fn from_local(self, p: (f32, f32)) -> (f32, f32) {
        (p.0 + self.at.0, p.1 + self.at.1)
    }
    /// `p` clamped to the area's pixels ([0, size − 1] in it)
    fn clamp(self, p: (f32, f32)) -> (f32, f32) {
        let l = self.to_local(p);
        self.from_local((
            l.0.clamp(0.0, (self.size.0 - 1.0).max(0.0)),
            l.1.clamp(0.0, (self.size.1 - 1.0).max(0.0)),
        ))
    }
    fn contains(self, p: (f32, f32)) -> bool {
        let l = self.to_local(p);
        l.0 >= 0.0 && l.1 >= 0.0 && l.0 < self.size.0 && l.1 < self.size.1
    }
    /// (x, y, w, h) in whole units of `1 / scale` px (Wayland's surface units)
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn units(self, scale: f64) -> (i32, i32, i32, i32) {
        let u = |v: f32| (v as f64 / scale).round() as i32;
        (u(self.at.0), u(self.at.1), u(self.size.0), u(self.size.1))
    }
}

/// Raw handler maths. Absolute devices: `u` = position on the device (0..1) mapped onto the window, or `p` =
/// the OS (screen-mapped) position in window px, both scaled about the window centre by `sens`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn abs_to_window(u: (f32, f32), sens: f32, size: (f32, f32)) -> (f32, f32) {
    (
        ((u.0 - 0.5) * sens + 0.5) * size.0,
        ((u.1 - 0.5) * sens + 0.5) * size.1,
    )
}
fn abs_screen(p: (f32, f32), sens: f32, size: (f32, f32)) -> (f32, f32) {
    let c = ((size.0 as i32 / 2) as f32, (size.1 as i32 / 2) as f32);
    ((p.0 - c.0) * sens + c.0, (p.1 - c.1) * sens + c.1)
}

/// X11 window properties winit cannot set: opacity as `_NET_WM_WINDOW_OPACITY` (what compositors use; native Wayland: `wayland::Wl`), pre-map fullscreen.
/// Also XInput2 raw motion with its source device: winit's raw events carry only the master pointer, so mice and tablets look alike there.
#[cfg(target_os = "linux")]
struct X11 {
    conn: x11rb::rust_connection::RustConnection,
    win: u32,
    atom: u32,
    /// raw motion selected; per source device its kind; last absolute position (0..1)
    raw: bool,
    devs: HashMap<u16, Dev>,
    last: (f64, f64),
}

#[cfg(target_os = "linux")]
enum Motion {
    Rel(f64, f64),
    Abs(f64, f64),
}

/// A raw motion source: relative, absolute with its X/Y ranges, or ignored.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum Dev {
    Rel,
    Abs([(f64, f64); 2]),
    Skip,
}

#[cfg(target_os = "linux")]
impl X11 {
    fn new(w: &winit::window::Window) -> Option<Self> {
        use winit::raw_window_handle::RawWindowHandle;
        use x11rb::protocol::xproto::ConnectionExt;
        let win = match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(h) => h.window as u32,
            RawWindowHandle::Xcb(h) => h.window.get(),
            _ => return None,
        };
        let (conn, _) = x11rb::connect(None).ok()?;
        let atom = conn
            .intern_atom(false, b"_NET_WM_WINDOW_OPACITY")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let raw = Self::select_raw(&conn, win).is_some();
        if rawlog() {
            eprintln!("rawlog: XI2 raw motion selected: {raw}")
        }
        Some(Self {
            conn,
            win,
            atom,
            raw,
            devs: HashMap::new(),
            last: (0.5, 0.5),
        })
    }
    /// The pointer relative to the window (X's last known position; may be outside it).
    fn pointer(&self) -> Option<(f32, f32)> {
        use x11rb::protocol::xproto::ConnectionExt;
        let r = self.conn.query_pointer(self.win).ok()?.reply().ok()?;
        r.same_screen.then_some((r.win_x as f32, r.win_y as f32))
    }
    fn select_raw(conn: &x11rb::rust_connection::RustConnection, win: u32) -> Option<()> {
        use x11rb::protocol::{
            xinput::{ConnectionExt as _, Device, EventMask, XIEventMask},
            xproto::ConnectionExt as _,
        };
        // 2.1+: raw events keep coming while a pointer grab (our confine) is active; 2.0 clients lose them
        conn.xinput_xi_query_version(2, 2).ok()?.reply().ok()?;
        let root = conn.get_geometry(win).ok()?.reply().ok()?.root;
        conn.xinput_xi_select_events(
            root,
            &[EventMask {
                deviceid: Device::ALL_MASTER.into(),
                mask: vec![XIEventMask::RAW_MOTION],
            }],
        )
        .ok()?
        .check()
        .ok()
    }
    /// Pending raw pointer motion, oldest first.
    fn motion(&mut self) -> Vec<Motion> {
        use x11rb::{
            connection::Connection,
            protocol::{
                xinput::{ConnectionExt as _, DeviceClassData, Fp3232, ValuatorMode},
                Event,
            },
        };
        let fp = |v: &Fp3232| v.integral as f64 + v.frac as f64 / 4294967296.0;
        let mut out = vec![];
        while let Ok(Some(e)) = self.conn.poll_for_event() {
            let Event::XinputRawMotion(e) = e else {
                continue;
            };
            // values come in mask-bit order; only axes 0 (x) and 1 (y) matter
            let (mut xy, mut n) = ([None; 2], 0);
            for bit in (0..e.valuator_mask.len() * 32)
                .filter(|b| e.valuator_mask[b / 32] >> (b % 32) & 1 != 0)
            {
                if bit < 2 {
                    xy[bit] = e.axisvalues_raw.get(n).map(fp)
                }
                n += 1;
            }
            if xy == [None; 2] {
                continue;
            }
            // shortcut: cached per device id; a replug reusing the id with another kind of device keeps the old mode until restart
            let conn = &self.conn;
            let dev = *self.devs.entry(e.sourceid).or_insert_with(|| {
                let Some(r) = conn
                    .xinput_xi_query_device(e.sourceid)
                    .ok()
                    .and_then(|c| c.reply().ok())
                else {
                    return Dev::Rel;
                };
                // XWayland's `xwayland-pointer` is the compositor's (absolute) pointer position echoed back; the mouse's deltas come raw-only
                // from `xwayland-relative-pointer`, tablets from `xwayland-tablet *`.
                // shortcut: compositors without relative-pointer support give no raw mouse motion at all; upgrade by falling back to CursorMoved
                if r.infos
                    .iter()
                    .any(|i| i.name.starts_with(b"xwayland-pointer"))
                {
                    if rawlog() {
                        eprintln!("rawlog: device {} skipped (xwayland-pointer)", e.sourceid)
                    }
                    return Dev::Skip;
                }
                // XWayland tablets post desktop pixels (`tablet_tool_motion`: surface position + window origin, POINTER_DESKTOP) whatever range
                // they advertise (0..262143), so they are normalized over the desktop like stable's MOUSE_VIRTUAL_DESKTOP.
                // shortcut: the root size is the one at connect time; a later monitor layout change needs a restart
                if r.infos
                    .iter()
                    .any(|i| i.name.starts_with(b"xwayland-tablet"))
                {
                    use x11rb::connection::Connection;
                    let root = &conn.setup().roots[0];
                    return Dev::Abs([
                        (0.0, root.width_in_pixels as f64),
                        (0.0, root.height_in_pixels as f64),
                    ]);
                }
                let mut a = [None; 2];
                for c in r.infos.iter().flat_map(|i| &i.classes) {
                    if let DeviceClassData::Valuator(v) = &c.data {
                        if v.number < 2
                            && v.mode == ValuatorMode::ABSOLUTE
                            && fp(&v.max) > fp(&v.min)
                        {
                            a[v.number as usize] = Some((fp(&v.min), fp(&v.max)))
                        }
                    }
                }
                let d = match a {
                    [Some(x), Some(y)] => Dev::Abs([x, y]),
                    _ => Dev::Rel,
                };
                if rawlog() {
                    eprintln!(
                        "rawlog: device {} {:?} = {}",
                        e.sourceid,
                        r.infos
                            .first()
                            .map(|i| String::from_utf8_lossy(&i.name).into_owned()),
                        match d {
                            Dev::Abs(_) => "absolute",
                            _ => "relative",
                        }
                    )
                }
                d
            });
            if rawlog() {
                eprintln!("rawlog: raw src {} {:?}", e.sourceid, xy)
            }
            out.push(match dev {
                Dev::Skip => continue,
                Dev::Abs(r) => {
                    let u = |i: usize, last| {
                        xy[i].map_or(last, |v: f64| (v - r[i].0) / (r[i].1 - r[i].0))
                    };
                    self.last = (u(0, self.last.0), u(1, self.last.1));
                    Motion::Abs(self.last.0, self.last.1)
                }
                Dev::Rel => Motion::Rel(xy[0].unwrap_or(0.0), xy[1].unwrap_or(0.0)),
            });
        }
        out
    }
    fn set(&self, a: f64) {
        use x11rb::{
            connection::Connection,
            protocol::xproto::{AtomEnum, ConnectionExt, PropMode},
            wrapper::ConnectionExt as _,
        };
        // fully opaque = no property, so the compositor can unredirect fullscreen again
        let _ = if a >= 1.0 {
            self.conn.delete_property(self.win, self.atom).map(drop)
        } else {
            self.conn
                .change_property32(
                    PropMode::REPLACE,
                    self.win,
                    self.atom,
                    AtomEnum::CARDINAL,
                    &[(a.max(0.0) * u32::MAX as f64) as u32],
                )
                .map(drop)
        };
        let _ = self.conn.flush();
    }
    /// The X input focus is still this window: a focus-out was only a keyboard grab (a desktop hotkey such as a volume key, whose
    /// OSD grabs the keyboard while it is held), which Windows (stable) never reports as the window losing focus.
    fn has_focus(&self) -> bool {
        use x11rb::protocol::xproto::ConnectionExt;
        self.conn
            .get_input_focus()
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|r| r.focus == self.win)
    }
    /// Pre-map `_NET_WM_STATE_FULLSCREEN`: the window is created hidden (for the fade), and WMs ignore winit's fullscreen request to unmapped windows.
    fn fullscreen(&self) {
        use x11rb::{
            connection::Connection,
            protocol::xproto::{AtomEnum, ConnectionExt, PropMode},
            wrapper::ConnectionExt as _,
        };
        let atom = |n: &[u8]| {
            self.conn
                .intern_atom(false, n)
                .ok()?
                .reply()
                .ok()
                .map(|r| r.atom)
        };
        if let (Some(state), Some(fs)) = (atom(b"_NET_WM_STATE"), atom(b"_NET_WM_STATE_FULLSCREEN"))
        {
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                self.win,
                state,
                AtomEnum::ATOM,
                &[fs],
            );
            let _ = self.conn.flush();
        }
    }
}

impl State {
    /// The system clipboard (None: unavailable here).
    fn clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new()
                .map_err(|e| eprintln!("clipboard: {e}"))
                .ok()
        }
        self.clipboard.as_mut()
    }

    fn create(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        // hardware first: Windows also lists its GL 1.1 software renderer (GDI Generic, alpha 0), which has no shaders
        // Wayland: buffers with an alpha channel (kept at 1), since compositors take a surface without one as opaque whatever its
        // opacity, and the opening / closing fade then shows black instead of the desktop
        #[cfg(target_os = "linux")]
        let argb = winit::platform::wayland::ActiveEventLoopExtWayland::is_wayland(el);
        #[cfg(not(target_os = "linux"))]
        let argb = false;
        let (window, config) = DisplayBuilder::new()
            .with_window_attributes(self.attrs.take())
            .build(
                el,
                ConfigTemplateBuilder::new()
                    .with_alpha_size(0)
                    .with_transparency(false),
                |c| {
                    c.min_by_key(|c| {
                        (
                            !c.hardware_accelerated(),
                            if argb {
                                (c.alpha_size() != 8) as u8
                            } else {
                                c.alpha_size()
                            },
                            c.num_samples(),
                        )
                    })
                    .expect("no GL config")
                },
            )
            .map_err(|e| e.to_string())?;
        let window = window.ok_or("no window")?;
        let display = config.display();
        // (before any frame: the HDR choice below needs the compositor's colour manager)
        #[cfg(target_os = "linux")]
        {
            self.wl = crate::wayland::Wl::new(
                &window,
                matches!(&display, glutin::display::Display::Egl(d) if glutin::display::GetDisplayExtensions::extensions(d).contains("EGL_EXT_swap_tearing_hint")),
            );
            if let Some(w) = &self.wl {
                w.opacity(0.0)
            }
        }
        // HDR output (osmium's own): a half-float buffer described to the compositor as scRGB; native Wayland with desktop GL only.
        // shortcut: no HDR on X11, Windows or macOS (no colour description there), nor with GLES (no half-float render targets in ES 2.0)
        #[cfg(target_os = "linux")]
        {
            self.hdr_possible = self.wl.as_ref().is_some_and(|w| w.scrgb_supported())
                && matches!(&display, glutin::display::Display::Egl(d) if glutin::display::GetDisplayExtensions::extensions(d).contains("EGL_EXT_pixel_format_float"));
        }
        #[cfg(target_os = "linux")]
        let hdr_config = (self.want_hdr && !self.want_gles && self.hdr_possible)
            .then(|| {
                unsafe {
                    display.find_configs(
                        ConfigTemplateBuilder::new()
                            .with_float_pixels(true)
                            .with_alpha_size(0)
                            .with_transparency(false)
                            .build(),
                    )
                }
                .ok()
            })
            .flatten()
            .and_then(|cs| {
                cs.filter(|c| {
                    c.float_pixels()
                        && matches!(
                            c.color_buffer_type(),
                            Some(glutin::config::ColorBufferType::Rgb { r_size: 16, .. })
                        )
                })
                .min_by_key(|c| {
                    (
                        !c.hardware_accelerated(),
                        (c.alpha_size() == 0) as u8,
                        c.num_samples(),
                    )
                })
            });
        #[cfg(not(target_os = "linux"))]
        let hdr_config: Option<glutin::config::Config> = None;
        let raw = window.window_handle().ok().map(|h| h.as_raw());
        // stable's renderer runs on desktop GL, or on ANGLE (GLES 2.0) in compatibility mode; either way the other is the fallback
        let gles2 = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(Some(Version::new(2, 0))))
            .build(raw);
        // a compatibility profile: stable's GL code has no vertex array objects, which core profiles require
        let desktop = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(2, 1))))
            .with_profile(glutin::context::GlProfile::Compatibility)
            .build(raw);
        let (first, second) = if self.want_gles {
            (&gles2, &desktop)
        } else {
            (&desktop, &gles2)
        };
        let attrs = window
            .build_surface_attributes(Default::default())
            .map_err(|e| e.to_string())?;
        // the half-float config when HDR is on and it takes a desktop GL context and a window surface, else the normal one
        let hdr = hdr_config.and_then(|c| unsafe {
            let ctx = display.create_context(&c, &desktop).ok()?;
            let surface = display.create_window_surface(&c, &attrs).ok()?;
            Some((ctx, surface))
        });
        let float = hdr.is_some();
        let (ctx, surface, gles) = match hdr {
            Some((ctx, surface)) => (ctx, surface, false),
            None => {
                let (ctx, gles) = unsafe {
                    display
                        .create_context(&config, first)
                        .map(|c| (c, self.want_gles))
                        .or_else(|_| {
                            display
                                .create_context(&config, second)
                                .map(|c| (c, !self.want_gles))
                        })
                }
                .map_err(|e| e.to_string())?;
                (
                    ctx,
                    unsafe { display.create_window_surface(&config, &attrs) }
                        .map_err(|e| e.to_string())?,
                    gles,
                )
            }
        };
        self.gles = gles;
        // the colour description goes with the first frame (refused: the float buffer is shown as plain sRGB, drawn as without HDR)
        #[cfg(target_os = "linux")]
        {
            self.hdr = float && self.wl.as_mut().is_some_and(|w| w.set_scrgb());
        }
        #[cfg(not(target_os = "linux"))]
        let _ = float;
        let ctx = ctx.make_current(&surface).map_err(|e| e.to_string())?;
        // no vsync: presenting must not block the 1 ms input poll on the same thread
        let _ = surface.set_swap_interval(&ctx, SwapInterval::DontWait);
        let glow =
            unsafe { glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s)) };
        let gl = Gl {
            window: Arc::new(window),
            #[cfg(windows)]
            blank: winit::window::CustomCursor::from_rgba(vec![0u8; 4], 1, 1, 0, 0)
                .ok()
                .map(|c| el.create_custom_cursor(c)),
        };
        let window = &gl.window;
        gl.show_cursor(false);
        // stable's game form starts at Opacity 0; mapped only after that so it never flashes opaque
        #[cfg(target_os = "linux")]
        {
            self.x11 = X11::new(window);
            if let Some(x) = &self.x11 {
                x.set(0.0);
                if window.fullscreen().is_some() {
                    x.fullscreen()
                }
            }
        }
        // stable always knows the cursor (it polls the OS position); winit only reports it on motion, so start from the X pointer
        #[cfg(target_os = "linux")]
        if let Some(p) = self.x11.as_ref().and_then(X11::pointer) {
            (self.mouse, self.os) = (p, p)
        }
        #[cfg(windows)]
        gl.opacity(0.0);
        window.set_visible(true); // mapping is async: the cursor is confined on `Focused`
        self.made = Some(Parked((ctx, surface, glow)));
        // Android: a touch screen, the pointer is always "inside"
        #[cfg(target_os = "android")]
        {
            (self.config, self.inside) = (Some(config), true);
        }
        self.gl = Some(gl);
        Ok(())
    }
}

impl State {
    /// What the game sees until its next update: where things stand now, and what happened since the last one.
    fn seen(&mut self) -> Seen {
        use std::mem::take;
        Seen {
            mouse: self.mouse,
            buttons: self.buttons.clone(),
            keys: self.keys.clone(),
            focused: self.focused,
            inside: self.inside,
            closed: self.closed,
            pen: self.pen,
            pressed: take(&mut self.pressed),
            clicked: take(&mut self.clicked),
            repeated: take(&mut self.repeated),
            wheel: take(&mut self.wheel),
            typed: take(&mut self.typed),
            edits: take(&mut self.edits),
            pen_pending: take(&mut self.pen_pending),
            #[cfg(target_os = "android")]
            size: self.size_px,
        }
    }
    /// Forget the keys and buttons pressed since the last update that are already up again.
    fn drop_taps(&mut self) {
        self.pressed.retain(|k| self.keys.contains(k));
        self.clicked
            .retain(|b| self.buttons.contains(b) || *b == MouseButton::Left && self.pen);
        self.pen_pending &= self.pen;
    }
    /// Whether the OS pointer was asked to move to `p` (window px): focused, game cursor in the window, and the platform allows it.
    fn warp_to(&mut self, p: (f32, f32)) -> bool {
        // "inside" is stable's client-rect test of the cursor position, not enter/leave events: a pointer resting on the
        // window as it maps may get no `CursorEntered` until it moves, and the warp was skipped
        let (w, h) = self.size();
        let inside = (0.0..w).contains(&self.mouse.0) && (0.0..h).contains(&self.mouse.1);
        if rawlog() {
            eprintln!(
                "rawlog: warp to {p:?} focused {} inside {inside} (game cursor {:?})",
                self.focused, self.mouse
            )
        }
        let Some(g) = self.gl.as_ref().filter(|_| self.focused && inside) else {
            return false;
        };
        let p = (p.0.round(), p.1.round());
        #[cfg(target_os = "linux")]
        let wl = {
            let s = g.window.scale_factor();
            self.wl
                .as_ref()
                .is_some_and(|w| w.warp((p.0 as f64 / s, p.1 as f64 / s)))
        };
        #[cfg(not(target_os = "linux"))]
        let wl = false;
        let ok = wl
            || g.window
                .set_cursor_position(winit::dpi::PhysicalPosition::new(p.0 as f64, p.1 as f64))
                .is_ok();
        if ok {
            (self.mouse, self.warp) = (p, Some((p, Instant::now())))
        }
        ok
    }
    #[cfg(test)]
    fn size(&self) -> (f32, f32) {
        self.test_size
    }
    #[cfg(all(not(test), target_os = "android"))]
    fn size(&self) -> (f32, f32) {
        (self.size_px.0 as f32, self.size_px.1 as f32)
    }
    #[cfg(all(not(test), not(target_os = "android")))]
    fn size(&self) -> (f32, f32) {
        self.gl.as_ref().map_or((0.0, 0.0), |g| {
            let s = g.window.inner_size();
            (s.width as f32, s.height as f32)
        })
    }
    /// A mouse event now is the OS's stand-in for a touch (within 300 ms of one, or while a finger is down), not a mouse's.
    // shortcut: a real mouse moved within 300 ms of a touch is ignored too; filter by the event's source (Windows' message signature) if that matters
    // (Android makes up no mouse events: its mouse events are a pen's, which must come through right after a palm or a finger)
    fn touch_mouse(&self) -> bool {
        !cfg!(target_os = "android")
            && (!self.touch.down.is_empty()
                || self
                    .touched
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(300)))
    }
    #[cfg(target_os = "linux")]
    fn x11_raw(&self) -> bool {
        self.x11.as_ref().is_some_and(|x| x.raw)
    }
    #[cfg(not(target_os = "linux"))]
    fn x11_raw(&self) -> bool {
        false
    }
    #[cfg(target_os = "linux")]
    fn wayland(&self) -> bool {
        self.wl.is_some()
    }
    #[cfg(not(target_os = "linux"))]
    fn wayland(&self) -> bool {
        false
    }
    /// The game's area in the window: the letterboxed one, else the whole window. stable's cursor tests, clamps and clip are all
    /// relative to it (its viewport).
    fn area(&self) -> Area {
        self.letterbox.unwrap_or(Area {
            at: (0.0, 0.0),
            size: self.size(),
        })
    }
    /// `p` rounded lies at least `margin` px inside the game area (stable's client-rect test).
    fn in_window(&self, p: (f32, f32), margin: f32) -> bool {
        let (a, (x, y)) = (self.area(), (p.0.round_ties_even(), p.1.round_ties_even()));
        let (x, y, (w, h)) = (x - a.at.0, y - a.at.1, a.size);
        x >= margin && x < w - margin && y >= margin && y < h - margin
    }
    /// Relative raw input drives the cursor: the game cursor is at least 1 px inside the window. The clamp to [0, size − 1] puts it on the
    /// edge pixel, which ends this, so the cursor can leave the window at the edge.
    fn raw_drives(&self) -> bool {
        self.input.raw
            && !self.abs
            && self.focused
            && self.inside
            && self.in_window(self.mouse, 1.0)
    }
    /// The relative raw cursor stopped on the edge pixel with the OS pointer still in the window and not yet put on it: OS positions
    /// until then are stale (from before the warp) and would pull the cursor back.
    fn awaiting_handoff(&self) -> bool {
        self.input.raw
            && !self.abs
            && self.focused
            && self.inside
            && !self.handed_off
            && !self.in_window(self.mouse, 1.0)
            && self.in_window(self.os, 0.0)
    }
    /// Clip while active, if raw relative input drives the cursor, or per ConfineMouse.
    /// shortcut: the editor exception (`!= OsuModes.Edit`) and the mode-specific gameplay clip (false in osu!) are not ported.
    fn confined(&self) -> bool {
        self.focused && (self.raw_drives() || self.input.confine)
    }
    /// Clip the OS cursor to `want` (window px) or release it. stable clips to its viewport, the letterboxed area; where only the whole
    /// window can be confined, the pointer is put back when it leaves the area (`soft_clip`).
    fn apply_confine(&mut self, want: Option<Area>) {
        self.soft_clip = None;
        let Some(gl) = &self.gl else { return };
        #[cfg(windows)]
        return clip_cursor(&gl.window, want);
        #[cfg(target_os = "linux")]
        if let Some(w) = self.wl.as_mut().filter(|w| w.can_confine()) {
            return w.confine(want.map(|a| a.units(gl.window.scale_factor())));
        }
        #[allow(unreachable_code)]
        {
            confine(&gl.window, want.is_some());
            // shortcut: X11 and macOS confine only to the whole window; the pointer is warped back into a letterboxed area instead
            // (a pointer grab of our own would take winit's events); upgrade with an XFixes pointer barrier if the warp shows
            self.soft_clip = want.filter(|a| {
                *a != Area {
                    at: (0.0, 0.0),
                    size: self.size(),
                }
            });
        }
    }
    /// stable clamps the raw cursor to the game area only while it clips the OS cursor
    fn clamp(&mut self) {
        if self.confined() {
            self.mouse = self.area().clamp(self.mouse)
        }
    }
    /// A relative raw delta: moves the game cursor by delta × sensitivity while the window is active and the pointer inside.
    fn rel(&mut self, d: (f64, f64)) {
        self.rel_seen = true;
        if !self.input.raw {
            return;
        }
        (self.abs, self.abs_raw) = (false, false);
        if !self.raw_drives() {
            return;
        }
        self.handed_off = false;
        // in an emulated video mode a mouse count is still one pixel of that mode
        let s = self.mode_scale.unwrap_or((1.0, 1.0));
        self.mouse = (
            self.mouse.0 + d.0 as f32 * self.input.sens * s.0,
            self.mouse.1 + d.1 as f32 * self.input.sens * s.1,
        );
        self.clamp();
    }
    /// An absolute raw position (0..1 on the device). Without AbsoluteToOsuWindow the screen-mapped OS position (`CursorMoved`) is used instead.
    #[cfg(target_os = "linux")]
    fn abs(&mut self, u: (f64, f64)) {
        if !self.input.raw {
            return;
        }
        (self.abs, self.abs_raw) = (true, self.input.abs_to_window);
        if !self.focused || !self.input.abs_to_window {
            return;
        }
        let a = self.area();
        self.mouse = a.from_local(abs_to_window(
            (u.0 as f32, u.1 as f32),
            self.input.sens,
            a.size,
        ));
        self.clamp();
    }
    /// A pen on a native Wayland window (`p` in window px): an absolute device that only reports where it is on the window.
    /// shortcut: AbsoluteToOsuWindow has no effect there (the tablet protocol gives no device coordinates); OSM_X11=1 has it
    #[cfg(target_os = "linux")]
    fn pen_event(&mut self, e: crate::wayland::Pen) {
        match e {
            crate::wayland::Pen::Move(x, y) => {
                let p = (x as f32, y as f32);
                if rawlog() {
                    eprintln!(
                        "rawlog: pen {p:?} game {:?} raw {} focused {}",
                        self.mouse, self.input.raw, self.focused
                    )
                }
                self.pen_at = Some((
                    p,
                    self.pen_at
                        .map_or((0.0, 0.0), |(o, _)| (p.0 - o.0, p.1 - o.1)),
                ));
                // a pen's position is never a stale pointer one: no warp to wait for, nothing to resync
                (self.inside, self.rel_seen, self.warp, self.resync, self.os) =
                    (true, false, None, false, p);
                if self.input.raw {
                    (self.abs, self.abs_raw) = (true, false)
                }
                self.mouse = if self.input.raw { self.scaled(p) } else { p };
                // (the compositor confines only the mouse pointer: a pen can go past the edge, the game cursor stops there)
                self.clamp()
            }
            // Out of range, the cursor stays where it was, still in the window (as on Windows); moved off the window, it is outside.
            // shortcut: the protocol doesn't tell which, so a pen whose next step would have crossed the edge has left; a pen stopping
            // just short of the edge before leaving still counts as inside
            crate::wayland::Pen::Leave => {
                if let Some((p, d)) = self.pen_at.take() {
                    let next = (p.0 + d.0, p.1 + d.1);
                    let out = !Area {
                        at: (0.0, 0.0),
                        size: self.size(),
                    }
                    .contains(next);
                    self.inside = !out
                        || self.confined()
                        || self.wl.as_ref().is_some_and(|w| w.pointer_inside())
                }
            }
            crate::wayland::Pen::Button(b, true) => {
                self.buttons.insert(b);
                self.clicked.push(b)
            }
            crate::wayland::Pen::Button(b, false) => {
                self.buttons.remove(&b);
            }
        }
    }
    /// An absolute device's screen-mapped position scaled by the sensitivity about the game area's centre.
    fn scaled(&self, p: (f32, f32)) -> (f32, f32) {
        let a = self.area();
        a.from_local(abs_screen(a.to_local(p), self.input.sens, a.size))
    }
    fn cursor_moved(&mut self, p: (f32, f32)) {
        if rawlog() {
            eprintln!(
                "rawlog: CursorMoved {p:?} game {:?} raw {} abs {} focused {} inside {}",
                self.mouse, self.input.raw, self.abs, self.focused, self.inside
            )
        }
        // a soft clip: the pointer left the letterboxed area, put it back on its edge
        if let Some(a) = self.soft_clip.filter(|a| !a.contains(p)) {
            if self.warp_to(a.clamp(p)) {
                self.os = p;
                return;
            }
        }
        self.os = p;
        let waiting = self.awaiting_handoff();
        let warped = match self.warp.take() {
            Some((w, _)) if (w.0 - p.0).abs() < 1.0 && (w.1 - p.1).abs() < 1.0 => {
                self.handed_off = true;
                true
            }
            // a position queued before the edge warp landed: keep waiting for it (a refused warp gives up, the cursor then jumps)
            // (without raw input too: a stale position would put the game cursor back where the OS pointer was)
            Some(w) if (waiting || !self.input.raw) && w.1.elapsed() < HANDOFF_WAIT => {
                self.warp = Some(w);
                if !self.input.raw {
                    return;
                }
                false
            }
            Some(_) => {
                self.handed_off = true;
                false
            }
            None => false,
        };
        let rel = std::mem::take(&mut self.rel_seen);
        if !self.input.raw || std::mem::take(&mut self.resync) {
            self.mouse = p;
            return;
        }
        if warped || self.awaiting_handoff() {
            return;
        }
        // shortcut: without the X11 source device, a move with no raw delta before it is taken as an absolute device (winit reports only relative motion)
        if !self.x11_raw() && !rel {
            (self.abs, self.abs_raw) = (true, false)
        }
        if self.abs {
            if !self.abs_raw {
                self.mouse = self.scaled(p);
                self.clamp()
            }
        } else if !self.raw_drives() {
            self.mouse = p
        }
    }
}

impl ApplicationHandler for State {
    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, ev: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = ev {
            if self.touch_mouse() {
                return;
            }
            if rawlog() {
                eprintln!(
                    "rawlog: winit MouseMotion {delta:?} (used: {})",
                    !self.x11_raw()
                )
            }
            if !self.x11_raw() {
                self.rel(delta)
            }
        }
    }

    /// The event loop was another window's: its `resumed` is long past.
    #[cfg(target_os = "android")]
    fn new_events(&mut self, el: &ActiveEventLoop, _: winit::event::StartCause) {
        if self.took_over
            && ANDROID_APP
                .get()
                .is_some_and(|a| a.native_window().is_some())
        {
            self.took_over = false;
            self.focused = true;
            self.resumed(el)
        }
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gl.is_none() && self.err.is_none() {
            if let Err(e) = self.create(el) {
                self.err = Some(e)
            }
        }
        // Android: back from the background, in a new native window
        #[cfg(target_os = "android")]
        {
            if self.suspended {
                (self.suspended, self.new_surface) = (false, true)
            }
            if let Some(g) = &self.gl {
                let s = g.window.inner_size();
                self.size_px = (s.width, s.height)
            }
        }
    }

    #[cfg(target_os = "android")]
    fn suspended(&mut self, _: &ActiveEventLoop) {
        (self.suspended, self.focused) = (true, false);
        self.keys.clear();
        self.held_as.clear();
        self.buttons.clear();
        self.touch = Touch::default()
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        #[cfg(target_os = "android")]
        if let WindowEvent::Resized(s) = &ev {
            self.size_px = (s.width, s.height)
        }
        match ev {
            WindowEvent::CloseRequested => (self.closed, self.close_req) = (true, true),
            WindowEvent::DroppedFile(p) => self.dropped.push(p),
            // the OS drops the grab when focus leaves; take it back on return (Wayland also needs pointer focus first). The raw cursor
            // restarts from the OS pointer (stable's handler is re-seeded from it).
            WindowEvent::Focused(true) | WindowEvent::CursorEntered { .. } => {
                if matches!(ev, WindowEvent::Focused(_)) {
                    self.focused = true
                } else {
                    self.inside = true
                }
                (self.grab, self.resync) = (None, true);
            }
            // keys released while another window has the keyboard send nothing: nothing stays held
            WindowEvent::Focused(false) => {
                #[cfg(target_os = "linux")]
                if self.x11.as_ref().is_some_and(X11::has_focus) {
                    self.grab_focus = true;
                    return;
                }
                (self.focused, self.grab_focus) = (false, false);
                self.keys.clear();
                self.held_as.clear();
            }
            WindowEvent::ModifiersChanged(m) => {
                let m = m.state();
                self.sync_modifiers(m.control_key(), m.shift_key(), m.alt_key())
            }
            WindowEvent::CursorLeft { .. } => self.inside = false,
            // Windows' clip is in screen coordinates: moving the window moves it (stable re-clips on LocationChanged)
            #[cfg(windows)]
            WindowEvent::Moved(_) => self.grab = None,
            WindowEvent::Resized(_)
                if self.windowed_size.is_some()
                    && self
                        .gl
                        .as_ref()
                        .is_some_and(|g| g.window.fullscreen().is_none()) =>
            {
                if let (Some(gl), Some(s)) = (&self.gl, self.windowed_size.take()) {
                    let _ = gl
                        .window
                        .request_inner_size(winit::dpi::PhysicalSize::new(s.0, s.1));
                }
            }
            WindowEvent::Resized(s) if self.fixed.is_some_and(|f| f != (s.width, s.height)) => {
                if let (Some(gl), Some(f)) = (&self.gl, self.fixed) {
                    let _ = gl
                        .window
                        .request_inner_size(winit::dpi::PhysicalSize::new(f.0, f.1));
                }
            }
            WindowEvent::CursorMoved { .. } | WindowEvent::MouseInput { .. }
                if self.touch_mouse() => {}
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_moved((position.x as f32, position.y as f32))
            }
            // touchpads report pixels: ~one notch per 50 px
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(_, y) => self.wheel += y,
                // touchpads send many small pixel deltas; osmium passes on only whole notches (stable: any movement in a frame is a notch)
                MouseScrollDelta::PixelDelta(p) if !crate::extras::enabled() => {
                    self.wheel += p.y as f32
                }
                MouseScrollDelta::PixelDelta(p) => {
                    self.wheel_px += p.y as f32;
                    let n = (self.wheel_px / 50.0).trunc();
                    self.wheel += n;
                    self.wheel_px -= n * 50.0;
                }
            },
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Pressed {
                    self.buttons.insert(button);
                    self.clicked.push(button);
                } else {
                    self.buttons.remove(&button);
                }
            }
            #[cfg(not(target_os = "android"))]
            WindowEvent::Touch(t) if self.input.tablet => match t.phase {
                winit::event::TouchPhase::Started => {
                    (self.pen, self.pen_pending) = (true, true);
                    self.clicked.push(MouseButton::Left)
                }
                winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled => {
                    self.pen = false
                }
                winit::event::TouchPhase::Moved => {}
            },
            // fingers through stable's touch handler (or osmium's touch aiming); Android: a tap on a text box brings up the keyboard,
            // elsewhere puts it away
            WindowEvent::Touch(t) => {
                use winit::event::TouchPhase::*;
                let at = (t.location.x as f32, t.location.y as f32);
                self.touched = Some(Instant::now());
                #[cfg(target_os = "android")]
                if t.phase == Started {
                    let on_box = self
                        .text_boxes
                        .iter()
                        .any(|b| at.0 >= b[0] && at.0 < b[2] && at.1 >= b[1] && at.1 < b[3]);
                    if let Some(g) = &self.gl {
                        g.window.set_ime_allowed(on_box)
                    }
                }
                self.touch_event(
                    match t.phase {
                        Started => TOUCH_DOWN,
                        Moved => TOUCH_MOVE,
                        Ended | Cancelled => TOUCH_UP,
                    },
                    at,
                    t.id as u32,
                );
            }
            // winit's synthetic events: the releases of held keys before a focus-out (a real one clears `keys` anyway) and the presses of
            // held keys after a focus-in; after a mere keyboard grab they would end held keys and press them again
            WindowEvent::KeyboardInput {
                is_synthetic: true,
                event,
                ..
            } if event.state == ElementState::Released || self.grab_focus => {}
            // Android's back key is the game's Escape
            #[cfg(target_os = "android")]
            WindowEvent::KeyboardInput {
                event:
                    winit::event::KeyEvent {
                        physical_key:
                            PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Android(4)),
                        state,
                        repeat,
                        ..
                    },
                ..
            } => {
                if state == ElementState::Pressed {
                    if !repeat {
                        self.pressed.push(KeyCode::Escape)
                    }
                    self.keys.insert(KeyCode::Escape);
                } else {
                    self.keys.remove(&KeyCode::Escape);
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                if let PhysicalKey::Code(phys) = event.physical_key {
                    if !is_synthetic {
                        self.grab_focus = false
                    }
                    let k = if event.state == ElementState::Pressed {
                        #[cfg(not(any(target_os = "android", target_os = "ios")))]
                        let unshifted = {
                            use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
                            event.key_without_modifiers()
                        };
                        #[cfg(any(target_os = "android", target_os = "ios"))]
                        let unshifted = event.logical_key.clone();
                        let k = layout_key(phys, unshifted.to_text(), &mut self.swaps);
                        *self.held_as.entry(phys).or_insert(k)
                    } else {
                        self.held_as.remove(&phys).unwrap_or(phys)
                    };
                    if event.state == ElementState::Pressed {
                        let text: String = event
                            .text
                            .iter()
                            .flat_map(|t| t.chars())
                            .filter(|c| !c.is_control())
                            .collect();
                        self.typed.push_str(&text);
                        // the OS's auto-repeat is ignored (stable repeats keys with its own timer); typed text and the text boxes keep it
                        if !event.repeat {
                            self.pressed.push(k)
                        }
                        self.keys.insert(k);
                        if self.push_edit(k, text) {
                            if let Some(t) = self.clipboard().and_then(|c| c.get_text().ok()) {
                                if let Some(e) = self.edits.last_mut() {
                                    e.text = t
                                }
                            }
                        }
                    } else {
                        self.keys.remove(&k);
                    }
                }
            }
            _ => {}
        }
    }
}

/// How long OS positions are ignored while waiting for the edge hand-off warp to show up.
const HANDOFF_WAIT: Duration = Duration::from_millis(100);

/// `OSM_RAWLOG=1`: log raw input (devices, events, cursor moves, confine changes) to stderr.
fn rawlog() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OSM_RAWLOG").is_some())
}

/// Keep the cursor inside the window or let it go ("Confine mouse cursor").
/// shortcut: platforms without `Confined` (macOS) stay unconfined; `Locked` would freeze the reported position.
fn confine(w: &winit::window::Window, on: bool) {
    if let Err(e) = w.set_cursor_grab(if on {
        CursorGrabMode::Confined
    } else {
        CursorGrabMode::None
    }) {
        eprintln!("cursor confine: {e}")
    }
}

/// Windows: clip the cursor to `a` (window px) or release it, as stable does (`Cursor.Clip`, its viewport's screen rect).
#[cfg(windows)]
fn clip_cursor(w: &winit::window::Window, a: Option<Area>) {
    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn ClipCursor(r: *const Rect) -> i32;
    }
    let o = w.inner_position().unwrap_or_default();
    let r = a.map(|a| {
        let (x, y) = (o.x + a.at.0 as i32, o.y + a.at.1 as i32);
        Rect {
            left: x,
            top: y,
            right: x + a.size.0 as i32,
            bottom: y + a.size.1 as i32,
        }
    });
    unsafe { ClipCursor(r.as_ref().map_or(std::ptr::null(), |r| r as *const Rect)) };
}

/// What the game sees of the input between two `update`s (the shared `State` moves on meanwhile when another thread runs the event loop).
#[derive(Default)]
struct Seen {
    mouse: (f32, f32),
    buttons: HashSet<MouseButton>,
    keys: HashSet<KeyCode>,
    focused: bool,
    inside: bool,
    closed: bool,
    pen: bool,
    pressed: Vec<KeyCode>,
    clicked: Vec<MouseButton>,
    repeated: Vec<KeyCode>,
    wheel: f32,
    typed: String,
    edits: Vec<crate::text_edit::Edit>,
    pen_pending: bool,
    #[cfg(target_os = "android")]
    size: (u32, u32),
}

/// The event loop with the state it feeds, kept by the thread that made the window (an event loop cannot leave its thread).
// field order = drop order: the window (in the state), then the event loop (display connection)
struct Pump {
    sh: Arc<Mutex<State>>,
    el: EventLoop<()>,
}
thread_local! { static PUMP: RefCell<Option<Pump>> = const { RefCell::new(None) } }

/// The event handlers, each under the state's lock.
struct Locked<'a>(&'a Mutex<State>);
impl ApplicationHandler for Locked<'_> {
    fn device_event(&mut self, el: &ActiveEventLoop, id: DeviceId, ev: DeviceEvent) {
        self.0.lock().unwrap().device_event(el, id, ev)
    }
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.0.lock().unwrap().resumed(el)
    }
    #[cfg(target_os = "android")]
    fn suspended(&mut self, el: &ActiveEventLoop) {
        self.0.lock().unwrap().suspended(el)
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
        self.0.lock().unwrap().window_event(el, id, ev)
    }
}

impl Pump {
    /// Raw motion, then the pending window events (waiting up to `wait` for one), then what follows from them.
    fn step(&mut self, wait: Duration) {
        // raw motion before the window events, so a device switch is known before its `CursorMoved`
        #[cfg(target_os = "linux")]
        {
            let mut g = self.sh.lock().unwrap();
            for m in g.x11.as_mut().map(X11::motion).unwrap_or_default() {
                match m {
                    Motion::Rel(x, y) => g.rel((x, y)),
                    Motion::Abs(u, v) => g.abs((u, v)),
                }
            }
        }
        let exit = matches!(
            self.el.pump_app_events(Some(wait), &mut Locked(&self.sh)),
            PumpStatus::Exit(_)
        );
        #[cfg(any(windows, target_os = "macos"))]
        {
            let (want, window) = {
                let mut g = self.sh.lock().unwrap();
                (g.menu_want.take(), g.gl.as_ref().map(|g| g.window.clone()))
            };
            if let (Some(m), Some(w)) = (want, window) {
                native_menu::apply(m, &w)
            }
            let picked = native_menu::picked();
            if !picked.is_empty() {
                self.sh.lock().unwrap().menu_clicks.extend(picked)
            }
        }
        let mut g = self.sh.lock().unwrap();
        let g = &mut *g;
        if exit {
            g.closed = true
        }
        #[cfg(target_os = "linux")]
        if let Some(scale) = g.gl.as_ref().map(|g| g.window.scale_factor()) {
            let hide = !g.input.os_cursor;
            for e in g.wl.as_mut().map(|w| w.poll(hide)).unwrap_or_default() {
                // the protocol speaks surface units, the game window pixels
                g.pen_event(match e {
                    crate::wayland::Pen::Move(x, y) => {
                        crate::wayland::Pen::Move(x * scale, y * scale)
                    }
                    b => b,
                })
            }
            if let Some(w) = g.wl.as_mut() {
                g.dropped.extend(w.drops())
            }
        }
        // a relative raw cursor that stopped driving (on the edge pixel) while the OS pointer is in the window: the OS pointer is put on
        // it and drives from there, so leaving the window does not jump
        if g.awaiting_handoff() && g.warp.is_none() && (g.os == g.mouse || !g.warp_to(g.mouse)) {
            g.handed_off = true
        }
        let want = g.confined().then(|| g.area());
        if g.grab != Some(want) {
            if rawlog() {
                eprintln!("rawlog: confine {want:?}")
            }
            g.apply_confine(want);
            g.grab = Some(want)
        }
    }
}

/// The native menu bar (Windows: the window's own; macOS: the screen's), made and changed on the event loop's thread, which owns it.
#[cfg(any(windows, target_os = "macos"))]
mod native_menu {
    use crate::menubar::{Entry, Item};
    use muda::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
    use std::cell::RefCell;

    /// An item's handle, to change its state in place.
    enum Handle {
        Item(MenuItem),
        Check(CheckMenuItem),
        Sub(Submenu, Vec<Handle>),
        Sep,
    }

    thread_local! { static SHOWN: RefCell<Option<(Menu, Vec<Item>, Vec<Handle>)>> = const { RefCell::new(None) } }

    /// The text shown: Windows puts the shortcut after a tab (right-aligned, as WinForms shows it); macOS shows key equivalents only.
    fn label(i: &Item) -> String {
        if cfg!(windows) && !i.shortcut.is_empty() {
            format!("{}\t{}", i.text, i.shortcut)
        } else {
            i.text.clone()
        }
    }

    /// macOS: a Ctrl shortcut as the item's key equivalent (it then also works from the menu bar's side). Windows shows the text only;
    /// the game reads its keys itself.
    fn accel(i: &Item) -> Option<muda::accelerator::Accelerator> {
        if cfg!(target_os = "macos") && i.shortcut.starts_with("Ctrl+") {
            i.shortcut.parse().ok()
        } else {
            None
        }
    }

    fn build(items: &[Entry], add: &dyn Fn(&dyn IsMenuItem)) -> Vec<Handle> {
        items
            .iter()
            .map(|e| match e {
                Entry::Sep => {
                    add(&PredefinedMenuItem::separator());
                    Handle::Sep
                }
                Entry::Item(i) if !i.sub.is_empty() => {
                    let s = Submenu::new(label(i), i.enabled);
                    let kids = build(&i.sub, &|k| {
                        let _ = s.append(k);
                    });
                    add(&s);
                    Handle::Sub(s, kids)
                }
                Entry::Item(i) => match i.checked {
                    Some(c) => {
                        let m = CheckMenuItem::with_id(
                            i.id.to_string(),
                            label(i),
                            i.enabled,
                            c,
                            accel(i),
                        );
                        add(&m);
                        Handle::Check(m)
                    }
                    None => {
                        let m = MenuItem::with_id(i.id.to_string(), label(i), i.enabled, accel(i));
                        add(&m);
                        Handle::Item(m)
                    }
                },
            })
            .collect()
    }

    /// Same items, only their states may differ.
    fn same_shape(a: &[Entry], b: &[Entry]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| match (a, b) {
                (Entry::Sep, Entry::Sep) => true,
                (Entry::Item(a), Entry::Item(b)) => {
                    a.id == b.id
                        && a.text == b.text
                        && a.shortcut == b.shortcut
                        && a.checked.is_some() == b.checked.is_some()
                        && same_shape(&a.sub, &b.sub)
                }
                _ => false,
            })
    }

    fn update(items: &[Entry], hs: &[Handle]) {
        for (e, h) in items.iter().zip(hs) {
            let Entry::Item(i) = e else { continue };
            match h {
                Handle::Item(m) => {
                    if m.is_enabled() != i.enabled {
                        m.set_enabled(i.enabled)
                    }
                }
                Handle::Check(m) => {
                    if m.is_enabled() != i.enabled {
                        m.set_enabled(i.enabled)
                    }
                    if Some(m.is_checked()) != i.checked {
                        m.set_checked(i.checked == Some(true))
                    }
                }
                Handle::Sub(s, kids) => {
                    if s.is_enabled() != i.enabled {
                        s.set_enabled(i.enabled)
                    }
                    update(&i.sub, kids)
                }
                Handle::Sep => {}
            }
        }
    }

    #[cfg(windows)]
    fn hwnd(w: &winit::window::Window) -> Option<isize> {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        }
    }

    fn attach(m: &Menu, w: &winit::window::Window, on: bool) {
        #[cfg(windows)]
        if let Some(h) = hwnd(w) {
            let r = unsafe {
                if on {
                    m.init_for_hwnd(h)
                } else {
                    m.remove_for_hwnd(h)
                }
            };
            if let Err(e) = r {
                eprintln!("menu bar: {e}")
            }
        }
        #[cfg(target_os = "macos")]
        {
            let _ = w;
            if on {
                m.init_for_nsapp()
            } else {
                m.remove_for_nsapp()
            }
        }
    }

    /// Show `want` (None: no menu bar): states change in place when the items are the same, else the menu is made anew.
    pub(super) fn apply(want: Option<Vec<Item>>, w: &winit::window::Window) {
        SHOWN.with_borrow_mut(|shown| {
            let tops = |v: &[Item]| v.iter().cloned().map(Entry::Item).collect::<Vec<_>>();
            if let (Some((_, items, hs)), Some(want)) = (shown.as_mut(), want.as_ref()) {
                if same_shape(&tops(items), &tops(want)) {
                    update(&tops(want), hs);
                    *items = want.clone();
                    return;
                }
            }
            if let Some((m, ..)) = shown.take() {
                attach(&m, w, false)
            }
            let Some(want) = want else { return };
            let menu = Menu::new();
            // macOS: the first menu is the application's (named after it by the system)
            #[cfg(target_os = "macos")]
            {
                let app = Submenu::new("osmium", true);
                let _ = app.append_items(&[
                    &PredefinedMenuItem::hide(None),
                    &PredefinedMenuItem::hide_others(None),
                    &PredefinedMenuItem::show_all(None),
                ]);
                let _ = menu.append(&app);
            }
            let hs = build(&tops(&want), &|k| {
                let _ = menu.append(k);
            });
            attach(&menu, w, true);
            *shown = Some((menu, want, hs));
        })
    }

    /// The ids of the items picked since the last call.
    pub(super) fn picked() -> Vec<u32> {
        std::iter::from_fn(|| muda::MenuEvent::receiver().try_recv().ok())
            .filter_map(|e| e.id.0.parse().ok())
            .collect()
    }
}

/// Run this thread's event loop (the window made here) until `done`, about 1000 times a second: the input thread of the multi-threaded
/// mode, while the `Window` itself is with the update thread.
pub fn pump_until(done: impl Fn() -> bool) {
    while !done() {
        PUMP.with_borrow_mut(|p| match p {
            Some(p) => p.step(Duration::from_millis(1)),
            None => std::thread::sleep(Duration::from_millis(1)),
        })
    }
}

/// How a frame is shown: the window's size, the frame's top-left and size in it, and the swap's options.
#[derive(Clone, Copy)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Show {
    win: (usize, usize),
    at: (i32, i32),
    size: (usize, usize),
    tearing: bool,
    track: bool,
    flush: bool,
}

/// The GL context with everything made in it, on the one thread it is current on.
// field order = drop order: GL objects, context, surface, then the window they belong to (in the state)
struct GlSide {
    gpu: Gpu,
    ctx: PossiblyCurrentContext,
    surface: Surface<WindowSurface>,
    sh: Arc<Mutex<State>>,
    /// the window size the surface was last sized for
    sized: (usize, usize),
    /// Android: the config surfaces are made with (each return from the background brings a new window), and whether swaps wait for
    /// the refresh (see `start_draw_thread`)
    #[cfg(target_os = "android")]
    config: glutin::config::Config,
    #[cfg(target_os = "android")]
    vsync: bool,
}

impl GlSide {
    /// Draw the list: with `show` into its place in the window and swapped, else as it is and not shown. `shot`: the frame read back
    /// (RGBA rows, bottom first). Also the ms spent submitting and swapping.
    fn run(&mut self, cv: &Canvas, show: Option<Show>, shot: bool) -> ((f64, f64), Vec<u8>) {
        #[cfg(target_os = "android")]
        if !self.android_surface() {
            return Default::default();
        }
        let t = Instant::now();
        match show {
            Some(s) => {
                // the window was resized: its surface follows
                if s.win != self.sized {
                    if let (Some(w), Some(h)) = (
                        NonZeroU32::new(s.win.0 as u32),
                        NonZeroU32::new(s.win.1 as u32),
                    ) {
                        self.surface.resize(&self.ctx, w, h)
                    }
                    self.sized = s.win
                }
                self.gpu.draw_in(cv, s.win, s.at, s.size)
            }
            None => {
                self.gpu.unbind();
                self.gpu.draw(cv)
            }
        }
        let mut px = vec![0u8; if shot { cv.w * cv.h * 4 } else { 0 }];
        if shot {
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
        }
        let Some(s) = show else {
            return ((t.elapsed().as_secs_f64() * 1000.0, 0.0), px);
        };
        self.gpu.unbind();
        let t1 = Instant::now();
        #[cfg(target_os = "linux")]
        if let Some(w) = self.sh.lock().unwrap().wl.as_ref() {
            w.tearing(s.tearing);
            if s.track {
                w.track_frame()
            }
        }
        if let Err(e) = self.surface.swap_buffers(&self.ctx) {
            eprintln!("swap: {e}")
        }
        #[cfg(target_os = "android")]
        if self.vsync {
            self.pace()
        }
        let prof = (
            (t1 - t).as_secs_f64() * 1000.0,
            t1.elapsed().as_secs_f64() * 1000.0,
        );
        #[cfg(target_os = "linux")]
        if s.track && prof.0 + prof.1 >= crate::wayland::FREEZE_MS {
            crate::wayland::report_freeze(&format!(
                "draw: GL submit {:.0} ms, swap {:.0} ms",
                prof.0, prof.1
            ))
        }
        // ForceFrameFlush ("reduce dropped frames"): glFlush + glFinish after the swap
        if s.flush {
            unsafe {
                self.gpu.gl.flush();
                self.gpu.gl.finish()
            }
        }
        (prof, px)
    }
}

/// Android: the window's buffers made at `size` (None: the screen's own), which the display hardware scales to the screen when it shows
/// them, like a monitor showing a lower video mode: a weak GPU fills only the mode's pixels, and no stretch pass is drawn.
#[cfg(target_os = "android")]
fn android_buffers(size: Option<(usize, usize)>) {
    let Some(w) = ANDROID_APP.get().and_then(|a| a.native_window()) else {
        return;
    };
    let (bw, bh) = size.map_or((0, 0), |s| (s.0 as i32, s.1 as i32));
    // (opaque, like the screen-sized buffers the display composes directly)
    let format = size.map(|_| winit::platform::android::activity::ndk::hardware_buffer_format::HardwareBufferFormat::R8G8B8X8_UNORM);
    if let Err(e) = w.set_buffers_geometry(bw, bh, format) {
        eprintln!("android: buffer size {bw}x{bh}: {e}")
    }
}

/// Whether the compositor has two or more of the window's frames queued (`NATIVE_WINDOW_CONSUMER_RUNNING_BEHIND`, as of the last queued
/// frame). Android 5 has no NDK call for it (ANativeWindow_query came with Android 8), so it goes through the window's `query` entry,
/// part of the fixed ABI every GPU driver uses to talk to the window: after the base object (magic, version, 4 reserved pointers,
/// incRef, decRef), flags, min / max swap interval, xdpi, ydpi, 4 OEM words, then setSwapInterval and the three deprecated buffer
/// calls.
#[cfg(target_os = "android")]
fn window_running_behind() -> bool {
    const RUNNING_BEHIND: i32 = 9;
    type Query = unsafe extern "C" fn(*const std::ffi::c_void, i32, *mut i32) -> i32;
    let Some(w) = ANDROID_APP.get().and_then(|a| a.native_window()) else {
        return false;
    };
    let p = std::mem::size_of::<usize>();
    let fields = (8 + 6 * p + 20).next_multiple_of(p);
    let at = fields + 4 * p + 4 * p;
    let base = w.ptr().as_ptr() as *const u8;
    let mut v = 0;
    let ok = unsafe {
        let q = *(base.add(at) as *const Option<Query>);
        q.is_some_and(|q| q(base.cast(), RUNNING_BEHIND, &mut v) == 0)
    };
    ok && v != 0
}

#[cfg(target_os = "android")]
impl GlSide {
    /// Stamps the frame about to be swapped "show now" (EGL_ANDROID_presentation_time, Android 4.3+): the compositor then drops a
    /// queued frame once a newer one is due instead of showing every queued frame in turn, so the queue stops adding a frame of delay
    /// per waiting buffer (Android 5 tablet: queue → screen 50 ms, three refreshes, before).
    /// No frames waiting in line: after a swap, while the compositor still has two or more of the game's frames queued (it shows one per
    /// refresh, so each waiting frame is a refresh of delay; an Android 5 tablet had three, 50 ms from swap to screen), the GL thread
    /// waits a refresh before taking the next frame. Nothing is dropped, the queue just doesn't grow.
    fn pace(&mut self) {
        if window_running_behind() {
            std::thread::sleep(Duration::from_micros(16_400))
        }
    }

    /// Whether there is a surface to draw on: none in the background (nothing is drawn, and the game slows to ~60 updates a second
    /// meanwhile); back from it, a new one for the new window.
    fn android_surface(&mut self) -> bool {
        let mut g = self.sh.lock().unwrap();
        if g.suspended {
            drop(g);
            std::thread::sleep(Duration::from_millis(16));
            return false;
        }
        if !std::mem::take(&mut g.new_surface) {
            return true;
        }
        let Some(window) = g.gl.as_ref().map(|gl| gl.window.clone()) else {
            return false;
        };
        let buffers = g.buffers;
        drop(g);
        android_buffers(buffers);
        let made = window
            .build_surface_attributes(Default::default())
            .ok()
            .and_then(|a| {
                unsafe {
                    self.config
                        .display()
                        .create_window_surface(&self.config, &a)
                }
                .ok()
            });
        let Some(surface) = made else {
            eprintln!("android: no GL surface for the new window");
            return false;
        };
        if let Err(e) = self.ctx.make_current(&surface) {
            eprintln!("android: {e}");
            return false;
        }
        let _ = surface.set_swap_interval(
            &self.ctx,
            if self.vsync {
                SwapInterval::Wait(NonZeroU32::MIN)
            } else {
                SwapInterval::DontWait
            },
        );
        (self.surface, self.sized) = (surface, (0, 0));
        true
    }
}

/// A frame on its way to the draw thread, and a screenshot's way back.
struct Frame {
    cv: Canvas,
    show: Show,
    shot: Option<mpsc::Sender<Vec<u8>>>,
}

impl Frame {
    /// This frame is drawn instead of `old`: the textures that one had to upload are still wanted.
    fn take_work_of(&mut self, mut old: Frame) {
        self.cv.upload.append(&mut old.cv.upload);
        if let (Some(new), Some(old)) = (self.cv.prepared.as_mut(), old.cv.prepared.as_mut()) {
            new.take_work_of(old)
        }
    }
}

/// What the update and draw threads share: the newest frame not drawn yet (a newer one replaces it, like the spare buffer of lazer's
/// triple buffer, so neither thread waits for the other), the order to stop, and the last drawn frame's timings.
#[derive(Default)]
struct Queue {
    next: Mutex<(Option<Frame>, bool)>,
    wake: Condvar,
    prof: Mutex<(f64, f64)>,
}

/// Where GL runs: on the window's own thread (`here`), or on the draw thread.
// `here` is marked sendable for the `Window` around it, which changes threads only once GL has its own (`here` is None by then)
struct Drawer {
    here: Option<Parked<GlSide>>,
    thread: Option<(Arc<Queue>, std::thread::JoinHandle<()>)>,
    /// with the draw thread: the GPU's image bookkeeping, so frames are turned into vertices here (`gpu::prepare`) and the GL thread only
    /// issues GL calls (on a slow phone that was a fifth of its time)
    book: Option<crate::gpu::Book>,
}

impl Drawer {
    /// Draw and show a frame: at once on this thread, or handed to the draw thread (a screenshot waits for it).
    fn frame(&mut self, cv: Canvas, show: Show, shot: bool) -> ((f64, f64), Vec<u8>) {
        if let Some(gl) = &mut self.here {
            return gl.0.run(&cv, Some(show), shot);
        }
        let Some((q, _)) = &self.thread else {
            return Default::default();
        };
        let (tx, rx) = mpsc::channel();
        let mut cv = cv;
        if let Some(b) = &mut self.book {
            cv.prepared = Some(crate::gpu::prepare(b, &cv))
        }
        let mut f = Frame {
            cv,
            show,
            shot: shot.then_some(tx),
        };
        let mut next = q.next.lock().unwrap();
        // a frame the draw thread never got to: only its textures to upload are still wanted
        if let Some(old) = next.0.take() {
            f.take_work_of(old)
        }
        next.0 = Some(f);
        drop(next);
        q.wake.notify_one();
        let prof = *q.prof.lock().unwrap();
        (prof, rx.recv().unwrap_or_default())
    }
}

impl Drop for Drawer {
    fn drop(&mut self) {
        let Some((q, t)) = self.thread.take() else {
            return;
        };
        q.next.lock().unwrap().1 = true;
        q.wake.notify_one();
        let _ = t.join();
    }
}

// drop order: GL (its thread ended), then this side's hold on the window; the event loop stays with its thread
pub struct Window {
    gl: Drawer,
    sh: Arc<Mutex<State>>,
    st: Seen,
    w: Gl,
    /// a native Wayland window; the context is GLES; GL_MAX_TEXTURE_SIZE
    wayland: bool,
    gles: bool,
    hdr: bool,
    hdr_possible: bool,
    max_texture: i32,
    /// stable's open fade: opacity and the time of its last 10 ms timer tick, until it reaches 1
    fade_in: Option<(f64, Instant)>,
    /// letterboxing: the game's size and its top-left in the window (None: the game fills the window)
    game: Option<((usize, usize), (i32, i32))>,
    /// the monitor's mode when the window opened (stable's InitialDesktopResolution); glFinish after each swap (ForceFrameFlush)
    #[cfg_attr(target_os = "android", allow(dead_code))]
    desktop: (u32, u32),
    pub force_flush: bool,
    /// ms the last frame drawn spent submitting the draw list, and swapping
    pub prof: (f64, f64),
    /// frames may be shown as they come, mid-refresh, instead of at the next vblank (Wayland: a hint the compositor follows for a
    /// fullscreen window; elsewhere a swap without vsync already tears); `track_frames`: follow each frame to the screen (`presented`)
    pub tearing: bool,
    pub track_frames: bool,
    /// Wayland has no video mode switches: exclusive fullscreen there is a borderless window with the game rendered at the mode's size
    /// and stretched over it (what the monitor does with a real mode)
    mode: Option<(usize, usize)>,
    /// a drawn menu bar's strip at the top of the frame; the native menu last asked for
    inset: crate::menubar::Inset,
    menu_sent: Option<Vec<crate::menubar::Item>>,
}

/// The sizes offered as video modes where the monitor's own list is unknown (Wayland), besides its current one.
const EMULATED_MODES: [(u32, u32); 15] = [
    (800, 600),
    (1024, 768),
    (1280, 960),
    (1600, 1200),
    (1920, 1440),
    (1024, 600),
    (1280, 720),
    (1280, 800),
    (1366, 768),
    (1440, 900),
    (1600, 900),
    (1680, 1050),
    (1920, 1080),
    (1920, 1200),
    (2560, 1440),
];

impl Window {
    /// `res`: the resource DLLs with stable's shaders. `fullscreen`: borderless on the current monitor (`set_display` changes it later);
    /// `gles`: ask for a GLES 2.0 context first (compatibility mode), else desktop GL. `hdr`: HDR output where the platform has it (`hdr()`).
    pub fn new(
        title: &str,
        w: usize,
        h: usize,
        fullscreen: bool,
        gles: bool,
        hdr: bool,
        res: &[&Resources],
    ) -> Result<Self, String> {
        let attrs = WindowAttributes::default()
            .with_visible(false)
            .with_title(crate::extras::addons::brand(title))
            .with_inner_size(winit::dpi::PhysicalSize::new(w as u32, h as u32))
            .with_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)));
        Self::open(attrs, gles, hdr, res)
    }

    /// A fixed-size dialog window (WinForms FixedDialog without minimize / maximize, centred on the screen) with a `w` x `h` client area and
    /// the OS pointer shown.
    pub fn dialog(title: &str, w: usize, h: usize, res: &[&Resources]) -> Result<Self, String> {
        let attrs = WindowAttributes::default()
            .with_visible(false)
            .with_title(title)
            .with_inner_size(winit::dpi::PhysicalSize::new(w as u32, h as u32))
            .with_resizable(false)
            .with_enabled_buttons(winit::window::WindowButtons::CLOSE);
        let mut win = Self::open(attrs, false, false, res)?;
        win.sh.lock().unwrap().fixed = Some((w as u32, h as u32));
        let g = &win.w.window;
        if let Some(m) = g.current_monitor() {
            let (ms, mp, os) = (m.size(), m.position(), g.outer_size());
            g.set_outer_position(winit::dpi::PhysicalPosition::new(
                mp.x + (ms.width as i32 - os.width as i32) / 2,
                mp.y + (ms.height as i32 - os.height as i32) / 2,
            ));
        }
        // the crash window shows at once (no fade-in like the game window's)
        win.set_opacity(1.0);
        let input = win.sh.lock().unwrap().input;
        win.set_input(Input {
            os_cursor: true,
            confine: false,
            ..input
        });
        Ok(win)
    }

    /// The pointer is over the window.
    pub fn mouse_inside(&self) -> bool {
        self.st.inside
    }

    fn open(
        attrs: WindowAttributes,
        gles: bool,
        hdr: bool,
        res: &[&Resources],
    ) -> Result<Self, String> {
        #[cfg(not(target_os = "android"))]
        let mut b = EventLoop::builder();
        // native Wayland when the session has it (winit's default; pens come through `wayland::Wl`); OSM_X11=1 forces X11 / XWayland
        #[cfg(target_os = "linux")]
        if std::env::var_os("OSM_X11").is_some() {
            winit::platform::x11::EventLoopBuilderExtX11::with_x11(&mut b);
        }
        #[cfg(not(target_os = "android"))]
        let mut el = b.build().map_err(|e| e.to_string())?;
        // Android: a process gets one event loop, so the game takes over the one the download's window had
        #[cfg(target_os = "android")]
        let kept = PUMP.take().map(|p| p.el);
        #[cfg(target_os = "android")]
        let took_over = kept.is_some();
        #[cfg(target_os = "android")]
        if took_over {
            // that window's dropped GL context is still this thread's current one, which keeps its surface on the screen's window
            // (Android 5 then has no room for the game's)
            #[link(name = "EGL")]
            extern "C" {
                fn eglReleaseThread() -> u32;
            }
            unsafe { eglReleaseThread() };
        }
        #[cfg(target_os = "android")]
        let mut el = match kept {
            Some(el) => el,
            None => {
                let mut b = EventLoop::builder();
                winit::platform::android::EventLoopBuilderExtAndroid::with_android_app(
                    &mut b,
                    ANDROID_APP.get().ok_or("no Android activity")?.clone(),
                );
                b.build().map_err(|e| e.to_string())?
            }
        };
        let size = attrs.inner_size.map_or((0, 0), |s| {
            let s = s.to_physical::<u32>(1.0);
            (s.width, s.height)
        });
        let mut st = State {
            attrs: Some(attrs),
            want_gles: gles,
            want_hdr: hdr,
            #[cfg(target_os = "android")]
            took_over,
            ..State::default()
        };
        while st.gl.is_none() && st.err.is_none() {
            if let PumpStatus::Exit(c) =
                el.pump_app_events(Some(Duration::from_millis(10)), &mut st)
            {
                return Err(format!("event loop exited ({c})"));
            }
        }
        if let Some(e) = st.err.take() {
            return Err(e);
        }
        // Wayland: a window is on no monitor until its first frame is up (still fully transparent here), and the monitor's size and
        // modes are needed from the start
        let t = Instant::now();
        while st.wayland() && t.elapsed() < Duration::from_secs(1) {
            let (Some(g), Some(Parked((ctx, surface, gl)))) = (&st.gl, &st.made) else {
                break;
            };
            if g.window.current_monitor().is_some() {
                break;
            }
            unsafe {
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT)
            }
            let _ = surface.swap_buffers(ctx);
            if let PumpStatus::Exit(c) =
                el.pump_app_events(Some(Duration::from_millis(10)), &mut st)
            {
                return Err(format!("event loop exited ({c})"));
            }
        }
        let (Some(Parked((ctx, surface, fns))), Some(w)) = (st.made.take(), st.gl.clone()) else {
            return Err("no GL context".into());
        };
        let gpu = Gpu::new(fns, res, st.hdr)?;
        let max_texture = unsafe { gpu.gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) };
        let desktop = w.window.current_monitor().map_or(size, |m| {
            let s = m.size();
            (s.width, s.height)
        });
        let (wayland, gles, hdr, hdr_possible, seen) =
            (st.wayland(), st.gles, st.hdr, st.hdr_possible, st.seen());
        #[cfg(target_os = "android")]
        let config = st.config.clone().ok_or("no GL config")?;
        let sh = Arc::new(Mutex::new(st));
        PUMP.set(Some(Pump { sh: sh.clone(), el }));
        Ok(Self {
            gl: Drawer {
                here: Some(Parked(GlSide {
                    gpu,
                    ctx,
                    surface,
                    sh: sh.clone(),
                    sized: (0, 0),
                    #[cfg(target_os = "android")]
                    config,
                    #[cfg(target_os = "android")]
                    vsync: false,
                })),
                thread: None,
                book: None,
            },
            sh,
            st: seen,
            w,
            wayland,
            gles,
            hdr,
            hdr_possible,
            max_texture,
            fade_in: Some((0.0, Instant::now())),
            game: None,
            desktop,
            force_flush: false,
            prof: (0.0, 0.0),
            tearing: false,
            track_frames: false,
            mode: None,
            inset: Default::default(),
            menu_sent: None,
        })
    }

    /// Hand GL to a thread of its own (the draw thread), which draws the newest frame `present` was given. From then on the window may
    /// move to another thread (the update thread), leaving the one that made it to `pump_until`.
    pub fn start_draw_thread(&mut self) {
        let Some(Parked(GlSide {
            gpu,
            ctx,
            surface,
            sh,
            sized,
            #[cfg(target_os = "android")]
            config,
            ..
        })) = self.gl.here.take()
        else {
            return;
        };
        let mut gpu = gpu;
        self.gl.book = Some(gpu.take_book());
        #[cfg(not(target_os = "android"))]
        let config = ();
        let parked = Parked((
            gpu,
            ctx.make_not_current().expect("releasing the GL context"),
            surface,
            sh,
            config,
        ));
        let q = Arc::new(Queue::default());
        let q2 = q.clone();
        let t = std::thread::Builder::new()
            .name("draw".into())
            .spawn(move || {
                // (the whole of it: its parts alone are not sendable)
                let parked = parked;
                let Parked((gpu, ctx, surface, sh, _config)) = parked;
                let mut gl = GlSide {
                    gpu,
                    ctx: ctx
                        .make_current(&surface)
                        .expect("the GL context on the draw thread"),
                    surface,
                    sh,
                    sized,
                    #[cfg(target_os = "android")]
                    config: _config,
                    #[cfg(target_os = "android")]
                    vsync: true,
                };
                // Android's compositor never tears but throws away every frame replaced before the next refresh: with GL on its own thread
                // (nothing else waits for its swaps) the swap waits for the refresh, so the GPU draws only frames that are shown (Android 5
                // tablet: 13 fps shown without, 31-37 with; the rest were drawn and dropped)
                #[cfg(target_os = "android")]
                let _ = gl
                    .surface
                    .set_swap_interval(&gl.ctx, SwapInterval::Wait(NonZeroU32::MIN));
                loop {
                    let mut next = q2.next.lock().unwrap();
                    let f = loop {
                        if let Some(f) = next.0.take() {
                            break f;
                        }
                        if next.1 {
                            return;
                        }
                        next = q2.wake.wait(next).unwrap()
                    };
                    drop(next);
                    // in the background nothing is drawn: the frame goes back, or its textures would be missing from every later one
                    #[cfg(target_os = "android")]
                    if !gl.android_surface() {
                        let mut f = f;
                        f.shot = None;
                        let mut next = q2.next.lock().unwrap();
                        match &mut next.0 {
                            Some(new) => new.take_work_of(f),
                            none => *none = Some(f),
                        }
                        continue;
                    }
                    let (prof, px) = gl.run(&f.cv, Some(f.show), f.shot.is_some());
                    *q2.prof.lock().unwrap() = prof;
                    if let Some(tx) = f.shot {
                        let _ = tx.send(px);
                    }
                }
            })
            .expect("starting the draw thread");
        self.gl.thread = Some((q, t));
    }

    /// Take in what happened since the last call; `is_key_pressed` and the like report it until the next one. Single-threaded, this
    /// also processes the pending events (non-blocking).
    pub fn update(&mut self) {
        // the game crashed (on any thread): it stops here while its crash window is up, which then ends the process
        while crate::crash::crashed() {
            std::thread::park()
        }
        let scale = self.mode.map(|_| self.scale());
        self.sh.lock().unwrap().mode_scale = scale;
        // the event loop, when it is this thread's (else its own thread runs it, see `pump_until`)
        PUMP.with_borrow_mut(|p| {
            if let Some(p) = p {
                p.step(Duration::ZERO)
            }
        });
        let mut g = self.sh.lock().unwrap();
        if let Some(t) = crate::text_edit::take_copied() {
            if let Some(c) = g.clipboard() {
                let _ = c.set_text(t);
            }
        }
        if g.blocked {
            let st = &mut *g;
            st.pressed.clear();
            st.clicked.clear();
            st.repeated.clear();
            st.typed.clear();
            st.edits.clear();
            st.buttons.clear();
            st.keys.clear();
            st.held_as.clear();
            (st.pen, st.pen_pending) = (false, false);
            st.wheel = 0.0;
        }
        g.step_repeat(std::time::Instant::now());
        self.st = g.seen();
        drop(g);
        // A 10 ms WinForms timer adds max(0.01, (1 - opacity) * 0.1) per tick (~320 ms to opaque)
        if let Some((a, last)) = &mut self.fade_in {
            let a0 = *a;
            // missed ticks coalesce into one, like WinForms timers (the startup load does not skip the fade)
            // the timer keeps its own 10 ms schedule (restarting it from the frame that saw the tick slowed the fade to the frame rate)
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

    /// A screen finished loading: keys and buttons tapped meanwhile don't reach it, only those still held (stable polls what is down, and
    /// doesn't while it loads).
    pub fn drop_taps(&mut self) {
        PUMP.with_borrow_mut(|p| {
            if let Some(p) = p {
                p.step(Duration::ZERO)
            }
        });
        self.sh.lock().unwrap().drop_taps()
    }

    /// Drop every button / key / wheel / text event from the next `update` on (stable's input handling off); the cursor keeps moving.
    pub fn block_input(&mut self, on: bool) {
        self.sh.lock().unwrap().blocked = on
    }

    /// Mouse options for the next `update`s. Leaving raw input puts the OS pointer on the game cursor when it is in the window (stable's
    /// mouse handler taking over), else the game cursor on the OS pointer.
    pub fn set_input(&mut self, i: Input) {
        let mut g = self.sh.lock().unwrap();
        if g.input.raw && !i.raw {
            let m = g.mouse;
            if !(g.in_window(g.os, 0.0) && g.warp_to(m)) {
                g.mouse = g.os
            }
        }
        let flip = g.input.os_cursor != i.os_cursor;
        g.input = i;
        // (not under the lock: the window's thread may have to answer, and its event handlers take the lock)
        drop(g);
        if flip {
            self.w.show_cursor(i.os_cursor)
        }
    }

    /// Window opacity (0..1; X11, Windows, or a Wayland compositor with alpha-modifier); stops the opening fade.
    pub fn set_opacity(&mut self, a: f64) {
        self.fade_in = None;
        self.apply_opacity(a)
    }

    fn apply_opacity(&self, a: f64) {
        #[cfg(target_os = "linux")]
        {
            let g = self.sh.lock().unwrap();
            if let Some(x) = &g.x11 {
                x.set(a)
            }
            if let Some(w) = &g.wl {
                w.opacity(a)
            }
        }
        #[cfg(windows)]
        self.w.opacity(a);
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = a;
    }

    pub fn is_open(&self) -> bool {
        !self.st.closed
    }
    /// Files dropped on the window (stable's `DragDrop` handler) since the last call; `push_dropped` queues more.
    pub fn take_dropped(&mut self) -> Vec<std::path::PathBuf> {
        std::mem::take(&mut self.sh.lock().unwrap().dropped)
    }
    pub fn push_dropped(&mut self, p: std::path::PathBuf) {
        self.sh.lock().unwrap().dropped.push(p)
    }
    /// For another thread: queues a file as a drop and, when the window is minimized, restores and raises it (stable's IPC
    /// `HandleArguments` from a second launch).
    // shortcut: stable restores only when the file is accepted (its mode isn't Unknown); this restores for any file, upgrade if it matters
    pub fn opener(&self) -> impl Fn(std::path::PathBuf) + Send + 'static {
        let sh = self.sh.clone();
        move |p| {
            let mut g = sh.lock().unwrap();
            g.dropped.push(p);
            if let Some(w) =
                g.gl.as_ref()
                    .map(|g| g.window.clone())
                    .filter(|w| w.is_minimized() == Some(true))
            {
                w.set_minimized(false);
                w.focus_window()
            }
        }
    }
    /// A close request (X / Alt+F4) not taken yet: clears it and reopens the window, for callers that run stable's exit sequence instead
    /// (stable's close handler cancels FormClosing outside Exit mode).
    pub fn take_close_request(&mut self) -> bool {
        let mut g = self.sh.lock().unwrap();
        std::mem::take(&mut g.close_req) && {
            (g.closed, self.st.closed) = (false, false);
            true
        }
    }
    /// The game's size: the window's client area, the letterboxed area within it, or the emulated video mode's.
    pub fn get_size(&self) -> (usize, usize) {
        self.inset.game(self.frame_size())
    }
    /// The frame's size: the game's plus a drawn menu bar's strip (the window, its letterboxed area or the emulated mode).
    pub fn frame_size(&self) -> (usize, usize) {
        self.game
            .map(|g| g.0)
            .or(self.mode)
            .unwrap_or_else(|| self.window_size())
    }
    /// A strip of `px` at the top of the frame for a drawn menu bar (0: none): the game gets the rest (`get_size`, the mouse).
    pub fn set_bar(&mut self, px: usize) {
        self.inset.px = px;
        if px == 0 {
            self.inset.chrome = None
        }
    }
    /// The drawn bar's canvas (frame-sized) for the next `present`.
    pub fn set_chrome(&mut self, cv: Canvas) {
        self.inset.chrome = Some(cv)
    }
    /// The window shows a native menu bar (`set_menu`): the window's own on Windows, the screen's on macOS. Elsewhere, and in stable
    /// mode (LEGACY=1, where stable's WinForms bar is drawn instead), none.
    pub fn native_menu(&self) -> bool {
        cfg!(any(windows, target_os = "macos")) && crate::extras::enabled()
    }
    /// The native menu bar's contents (None: none); its items picked come back from `take_menu_clicks`.
    pub fn set_menu(&mut self, m: Option<Vec<crate::menubar::Item>>) {
        if self.menu_sent == m || !self.native_menu() {
            return;
        }
        self.menu_sent = m.clone();
        self.sh.lock().unwrap().menu_want = Some(m);
    }
    pub fn take_menu_clicks(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.sh.lock().unwrap().menu_clicks)
    }
    /// The title bar's maximize button (stable turns it off outside song select and a few other screens).
    pub fn set_maximizable(&self, on: bool) {
        #[cfg(not(target_os = "android"))]
        {
            let b = self.w.window.enabled_buttons();
            self.w.window.set_enabled_buttons(if on {
                b | winit::window::WindowButtons::MAXIMIZE
            } else {
                b - winit::window::WindowButtons::MAXIMIZE
            })
        }
        #[cfg(target_os = "android")]
        let _ = on;
    }
    /// The display's scale (DPI / 96).
    pub fn scale_factor(&self) -> f32 {
        self.w.window.scale_factor() as f32
    }
    /// Window px per game px (1 unless a video mode is emulated).
    fn scale(&self) -> (f32, f32) {
        let (w, m) = (
            self.window_size(),
            self.mode
                .filter(|m| self.game.is_none() && m.0 > 0 && m.1 > 0),
        );
        m.map_or((1.0, 1.0), |m| {
            (w.0 as f32 / m.0 as f32, w.1 as f32 / m.1 as f32)
        })
    }
    /// How the frame is shown: the window's size, the frame's place in it, the swap's options.
    fn show(&self, cv: &Canvas) -> Show {
        // Android: an emulated mode is the window's own buffer size (the display scales it, `android_buffers`), drawn as is
        #[cfg(target_os = "android")]
        if let (Some(m), None) = (self.mode, self.game) {
            return Show {
                win: m,
                at: (0, 0),
                size: m,
                tearing: self.tearing,
                track: self.track_frames,
                flush: self.force_flush,
            };
        }
        let win = self.window_size();
        let (size, at) = if self.mode.is_some() && self.game.is_none() {
            (win, (0, 0))
        } else {
            ((cv.w, cv.h), self.game.map_or((0, 0), |g| g.1))
        };
        Show {
            win,
            at,
            size,
            tearing: self.tearing,
            track: self.track_frames,
            flush: self.force_flush,
        }
    }
    /// The window's client size in px.
    #[cfg(not(target_os = "android"))]
    pub fn window_size(&self) -> (usize, usize) {
        let s = self.w.window.inner_size();
        (s.width as usize, s.height as usize)
    }
    #[cfg(target_os = "android")]
    pub fn window_size(&self) -> (usize, usize) {
        (self.st.size.0 as usize, self.st.size.1 as usize)
    }
    fn offset(&self) -> (f32, f32) {
        self.game
            .map_or((0.0, 0.0), |g| (g.1 .0 as f32, g.1 .1 as f32))
    }
    /// Cursor position in game pixels (the window's, less the letterbox offset).
    pub fn get_mouse_pos(&self) -> (f32, f32) {
        let (o, s) = (self.offset(), self.scale());
        (
            (self.st.mouse.0 - o.0) / s.0,
            (self.st.mouse.1 - o.1) / s.1 - self.inset.px as f32,
        )
    }
    /// Move the OS cursor (game pixels), only while the window is focused and the cursor inside it.
    /// Wayland compositors without pointer-warp refuse: no-op there.
    pub fn set_mouse_pos(&mut self, p: (f32, f32)) {
        let (o, s) = (self.offset(), self.scale());
        let mut g = self.sh.lock().unwrap();
        if g.warp_to((p.0 * s.0 + o.0, (p.1 + self.inset.px as f32) * s.1 + o.1)) {
            self.st.mouse = g.mouse
        }
    }

    /// Letterboxing: the game at `size`, its top-left at `at` in the window (None: it fills the window).
    pub fn set_letterbox(&mut self, g: Option<((usize, usize), (i32, i32))>) {
        self.game = g;
        self.sh.lock().unwrap().letterbox = g.map(|(s, at)| Area {
            at: (at.0 as f32, at.1 as f32),
            size: (s.0 as f32, s.1 as f32),
        });
    }
    /// The monitor's resolution when the game started.
    #[cfg(not(target_os = "android"))]
    pub fn desktop_size(&self) -> (u32, u32) {
        self.desktop
    }
    /// (Android: the screen as the game holds it, landscape, whichever way it was when the app started)
    #[cfg(target_os = "android")]
    pub fn desktop_size(&self) -> (u32, u32) {
        let (w, h) = self.window_size();
        (w.max(h) as u32, w.min(h) as u32)
    }
    /// The current monitor's video mode sizes (stable's EnumDisplaySettings list). Wayland tells only the current one: the usual sizes
    /// that fit in it are offered too (emulated, see `mode`).
    pub fn video_modes(&self) -> Vec<(u32, u32)> {
        // Android: no modes either; emulated like Wayland's, plus three quarters of the screen's own size (same shape, ~half the pixels
        // for a GPU that can't fill the whole screen fast enough)
        #[cfg(target_os = "android")]
        {
            let n = self.desktop_size();
            return EMULATED_MODES
                .into_iter()
                .chain([(n.0 * 3 / 4, n.1 * 3 / 4)])
                .filter(|&e| e.0 <= n.0 && e.1 <= n.1 && e != n)
                .chain([n])
                .collect();
        }
        #[allow(unreachable_code)]
        let Some(m) = self.w.window.current_monitor() else {
            return vec![];
        };
        if !self.wayland {
            return m
                .video_modes()
                .map(|v| {
                    let s = v.size();
                    (s.width, s.height)
                })
                .collect();
        }
        let n = (m.size().width, m.size().height);
        EMULATED_MODES
            .into_iter()
            .filter(|&e| e.0 <= n.0 && e.1 <= n.1 && e != n)
            .chain([n])
            .collect()
    }
    /// The context is GLES (stable: running on ANGLE).
    pub fn gles(&self) -> bool {
        self.gles
    }
    /// The window shows HDR: frames go out as scRGB, so additive light can go past SDR white.
    pub fn hdr(&self) -> bool {
        self.hdr
    }
    /// HDR output can work here (whether or not it is on).
    pub fn hdr_possible(&self) -> bool {
        self.hdr_possible
    }
    /// A video mode of `size` exists (stable's test-only resolution change).
    pub fn can_change_to(&self, size: (u32, u32)) -> bool {
        self.video_modes().contains(&size)
    }

    /// Put the window in `d`. Exclusive picks the mode of that size at the monitor's refresh rate (else the fastest); a size no mode has
    /// falls back to borderless. Windowed is centred on the monitor. Wayland: exclusive is borderless with the mode emulated.
    pub fn set_display(&mut self, d: Display) {
        self.mode = match d {
            Display::Exclusive(w, h) if self.wayland || cfg!(target_os = "android") => {
                Some((w as usize, h as usize))
            }
            _ => None,
        };
        #[cfg(target_os = "android")]
        {
            self.sh.lock().unwrap().buffers = self.mode;
            android_buffers(self.mode);
        }
        let w = &self.w.window;
        match d {
            Display::Borderless => w.set_fullscreen(Some(Fullscreen::Borderless(None))),
            Display::Exclusive(mw, mh) => {
                let m = w.current_monitor();
                let rate = m.as_ref().and_then(|m| m.refresh_rate_millihertz());
                let mode = m.and_then(|m| {
                    m.video_modes()
                        .filter(|v| {
                            let s = v.size();
                            (s.width, s.height) == (mw, mh)
                        })
                        .max_by_key(|v| {
                            (
                                Some(v.refresh_rate_millihertz()) == rate,
                                v.refresh_rate_millihertz(),
                                v.bit_depth(),
                            )
                        })
                });
                w.set_fullscreen(Some(
                    mode.map_or(Fullscreen::Borderless(None), Fullscreen::Exclusive),
                ));
            }
            Display::Windowed(cw, ch) => {
                // Wayland: unsetting fullscreen on a window that isn't makes the compositor re-send its old size, undoing the resize below
                if w.fullscreen().is_some() {
                    w.set_fullscreen(None);
                    self.sh.lock().unwrap().windowed_size = Some((cw, ch))
                }
                let _ = w.request_inner_size(winit::dpi::PhysicalSize::new(cw, ch));
                if let Some(m) = w.current_monitor() {
                    let (p, s) = (m.position(), m.size());
                    let o = w.outer_size();
                    let (bw, bh) = (
                        o.width.saturating_sub(w.inner_size().width),
                        o.height.saturating_sub(w.inner_size().height),
                    );
                    w.set_outer_position(winit::dpi::PhysicalPosition::new(
                        p.x + (s.width as i32 - (cw + bw) as i32) / 2,
                        p.y + (s.height as i32 - (ch + bh) as i32) / 2,
                    ));
                }
            }
        }
    }

    /// Out of fullscreen, keeping the window where it is (stable leaving exclusive fullscreen when it loses focus). Unlike going
    /// fullscreen (winit's X11 backend then gives the window the input focus), this never takes the focus.
    /// An emulated mode has nothing to give back: the window stays.
    pub fn leave_fullscreen(&self) {
        if self.mode.is_none() {
            self.w.window.set_fullscreen(None)
        }
    }

    pub fn get_mouse_down(&self, b: MouseButton) -> bool {
        // (Android: a tap pressed since the last update counts as held for it even if already lifted, like a pen's contact)
        self.st.buttons.contains(&b)
            || (b == MouseButton::Left && (self.st.pen || self.st.pen_pending))
            || (cfg!(target_os = "android") && self.st.clicked.contains(&b))
    }
    /// Held mouse buttons as stable's input bits: 1 = left, 2 = right.
    pub fn mouse_buttons(&self) -> i32 {
        self.get_mouse_down(MouseButton::Left) as i32
            | (self.get_mouse_down(MouseButton::Right) as i32) << 1
    }
    pub fn is_key_down(&self, k: KeyCode) -> bool {
        self.st.keys.contains(&k)
    }
    /// Mouse button pressed during the last `update`.
    pub fn is_mouse_pressed(&self, b: MouseButton) -> bool {
        self.st.clicked.contains(&b)
    }
    pub fn is_key_pressed(&self, k: KeyCode) -> bool {
        self.st.pressed.contains(&k)
    }
    /// Auto-repeat events of `k` seen by the last `update`.
    pub fn key_repeats(&self, k: KeyCode) -> usize {
        self.st.repeated.iter().filter(|&&r| r == k).count()
    }
    /// The wheel since the last `update`: +1 up, −1 down, 0 none. Stable sends one wheel event per frame whatever the distance moved.
    pub fn wheel(&self) -> f32 {
        if self.st.wheel == 0.0 {
            0.0
        } else {
            self.st.wheel.signum()
        }
    }
    /// Wheel movement since the last `update`, in notches (+ = away from the user), for native-style text boxes.
    pub fn wheel_notches(&self) -> f32 {
        self.st.wheel
    }
    pub fn typed(&self) -> &str {
        &self.st.typed
    }
    pub fn set_title(&self, t: &str) {
        self.w.window.set_title(&crate::extras::addons::brand(t))
    }

    /// Draw the list and read the frame back (0x00RRGGBB rows, top first) without presenting it; for comparing against `Canvas::raster`.
    /// Single-threaded only.
    pub fn capture(&mut self, cv: &Canvas) -> Vec<u32> {
        let px = self
            .gl
            .here
            .as_mut()
            .expect("capture: GL is on the draw thread")
            .0
            .run(cv, None, true)
            .1;
        // shortcut: assert instead of returning alpha; the framebuffer must stay opaque (see `Gpu::tris2`)
        assert!(px.chunks(4).all(|p| p[3] == 255), "framebuffer alpha < 1");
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

    /// The window has focus (stable's `Game.IsActive`).
    pub fn focused(&self) -> bool {
        self.st.focused
    }
    /// The window is minimized (false where the platform can't tell).
    pub fn minimized(&self) -> bool {
        self.w.window.is_minimized().unwrap_or(false)
    }

    /// The window's monitor refresh rate in whole Hz (stable reads an int), 60 when unknown.
    pub fn refresh_rate(&self) -> f64 {
        self.w
            .window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .map_or(60.0, |m| (m as f64 / 1000.0).round())
    }

    /// The window's monitor height in px (a fullscreen window's size before the WM has applied it).
    #[cfg(not(target_os = "android"))]
    pub fn monitor_height(&self) -> Option<usize> {
        self.w
            .window
            .current_monitor()
            .map(|m| m.size().height as usize)
    }
    #[cfg(target_os = "android")]
    pub fn monitor_height(&self) -> Option<usize> {
        Some(self.desktop_size().1 as usize)
    }

    /// GL_MAX_TEXTURE_SIZE (stable's `MaxTextureSize`).
    pub fn max_texture_size(&self) -> i32 {
        self.max_texture
    }

    /// Draw the list, read the frame back as RGB rows (top first), then swap. Waits for the draw thread when GL is there.
    pub fn present_captured(&mut self, cv: &Canvas) -> Vec<u8> {
        #[cfg(target_os = "android")]
        self.take_text_boxes();
        let ((w, h), show) = ((cv.w, cv.h), self.show(cv));
        let (prof, px) = match &mut self.gl.here {
            Some(gl) => gl.0.run(cv, Some(show), true),
            None => self.gl.frame(cv.clone(), show, true),
        };
        self.prof = prof;
        if px.len() != w * h * 4 {
            return vec![0; w * h * 3];
        }
        (0..h)
            .rev()
            .flat_map(|y| {
                px[y * w * 4..][..w * 4]
                    .chunks(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Android: the text boxes drawn this frame, where a tap brings up the keyboard.
    #[cfg(target_os = "android")]
    fn take_text_boxes(&mut self) {
        let o = self.offset();
        self.sh.lock().unwrap().text_boxes = crate::text_edit::take_text_boxes()
            .into_iter()
            .map(|b| {
                [
                    b.rect[0] + o.0,
                    b.rect[1] + o.1,
                    b.rect[2] + o.0,
                    b.rect[3] + o.1,
                ]
            })
            .collect();
    }

    /// Minimize the window.
    pub fn minimize(&self) {
        self.w.window.set_minimized(true)
    }

    /// What became of the frames presented since the last call, with `track_frames` on (None: not a Wayland window).
    #[cfg(target_os = "linux")]
    pub fn presented(&mut self) -> Option<crate::wayland::Shown> {
        self.sh.lock().unwrap().wl.as_mut().map(|w| w.presented())
    }

    /// Draw the list on the GPU and swap: at once, or as the draw thread gets to it (unless a newer frame comes first).
    pub fn present(&mut self, cv: Canvas) {
        let cv = self.inset.compose(cv);
        #[cfg(target_os = "android")]
        self.take_text_boxes();
        let show = self.show(&cv);
        self.prof = self.gl.frame(cv, show, false).0;
    }
}

#[test]
fn taps_while_loading_are_dropped() {
    let mut st = State {
        pressed: vec![KeyCode::Escape, KeyCode::Enter],
        clicked: vec![MouseButton::Left, MouseButton::Right],
        pen_pending: true,
        ..State::default()
    };
    st.keys.insert(KeyCode::Enter);
    st.buttons.insert(MouseButton::Right);
    st.drop_taps();
    let s = st.seen();
    assert_eq!(
        (s.pressed, s.clicked, s.pen_pending),
        (vec![KeyCode::Enter], vec![MouseButton::Right], false)
    );
}

#[test]
fn raw_absolute_maps() {
    // sens 1: device corners = window corners, screen positions unchanged; sens 2 doubles the distance from the centre
    assert_eq!(abs_to_window((0.0, 1.0), 1.0, (800.0, 600.0)), (0.0, 600.0));
    assert_eq!(
        abs_to_window((0.75, 0.5), 2.0, (800.0, 600.0)),
        (800.0, 300.0)
    );
    assert_eq!(abs_screen((10.0, 20.0), 1.0, (801.0, 600.0)), (10.0, 20.0));
    assert_eq!(
        abs_screen((500.0, 300.0), 2.0, (800.0, 600.0)),
        (600.0, 300.0)
    );
}

#[test]
fn raw_cursor_clamps_to_letterboxed_area() {
    let area = Area {
        at: (100.0, 50.0),
        size: (600.0, 500.0),
    };
    let mut st = State {
        test_size: (800.0, 600.0),
        focused: true,
        inside: true,
        mouse: (690.0, 300.0),
        letterbox: Some(area),
        ..State::default()
    };
    (st.input.raw, st.input.sens, st.input.confine) = (true, 1.0, true);
    st.rel((50.0, 0.0));
    assert_eq!(st.mouse, (699.0, 300.0)); // the area's last pixel, not the window's
    assert!(st.confined() && st.area() == area);
}

#[cfg(target_os = "linux")]
#[test]
fn wayland_pens() {
    use crate::wayland::Pen::*;
    let st = |raw, sens, confine| State {
        test_size: (800.0, 600.0),
        focused: true,
        input: Input {
            raw,
            sens,
            confine,
            ..Input::default()
        },
        ..State::default()
    };
    // confined: the cursor stops at the edge; not confined: it follows the pen
    let mut s = st(false, 1.0, true);
    s.pen_event(Move(900.0, 100.0));
    assert_eq!(s.mouse, (799.0, 100.0));
    s.input.confine = false;
    s.pen_event(Move(900.0, 100.0));
    assert_eq!(s.mouse, (900.0, 100.0));
    // the sensitivity holds right after the focus came back, and a pending pointer warp doesn't freeze the pen
    let mut s = st(true, 0.5, false);
    s.resync = true;
    s.pen_event(Move(100.0, 100.0));
    assert_eq!(s.mouse, (250.0, 200.0));
    let mut s = st(false, 1.0, false);
    s.warp = Some(((400.0, 360.0), Instant::now()));
    s.pen_event(Move(100.0, 100.0));
    assert_eq!(s.mouse, (100.0, 100.0));
    // lifted in the middle: the cursor stays in the window; moved off the edge: it is outside
    s.pen_event(Move(110.0, 100.0));
    s.pen_event(Leave);
    assert!(s.inside);
    s.pen_event(Move(30.0, 100.0));
    s.pen_event(Move(10.0, 100.0));
    s.pen_event(Leave);
    assert!(!s.inside);
}

#[test]
fn raw_edge_ignores_stale_os_positions() {
    let mut st = State {
        test_size: (800.0, 600.0),
        focused: true,
        inside: true,
        mouse: (790.0, 300.0),
        os: (700.0, 300.0),
        ..State::default()
    };
    st.input.raw = true;
    st.input.sens = 2.0;
    st.rel((10.0, 0.0)); // hits the right edge pixel: raw stops driving
    assert_eq!(st.mouse, (799.0, 300.0));
    st.cursor_moved((705.0, 300.0)); // the OS pointer's own (stale) move, queued before the warp
    assert_eq!(st.mouse, (799.0, 300.0));
    st.warp = Some(((799.0, 300.0), Instant::now())); // `Window::warp` put the OS pointer on the game cursor
    st.cursor_moved((710.0, 300.0)); // still stale
    assert_eq!(st.mouse, (799.0, 300.0));
    st.cursor_moved((799.0, 300.0)); // the warp's echo: the OS pointer drives from here
    st.rel((-2.0, 0.0)); // each OS move follows its raw delta, which doesn't move the game cursor while the OS pointer drives
    st.cursor_moved((795.0, 300.0));
    assert_eq!(st.mouse, (795.0, 300.0));
    st.rel((-1.0, 0.0)); // back inside: raw drives again
    assert_eq!(st.mouse, (793.0, 300.0));
    // a refused warp (no echo) gives up after HANDOFF_WAIT and takes the OS position
    st.rel((10.0, 0.0));
    st.warp = Some(((799.0, 300.0), Instant::now() - HANDOFF_WAIT));
    st.rel((-1.0, 0.0));
    st.cursor_moved((720.0, 300.0));
    assert_eq!(st.mouse, (720.0, 300.0));
}

include!("window_shared.rs");
include!("window_touch.rs");
