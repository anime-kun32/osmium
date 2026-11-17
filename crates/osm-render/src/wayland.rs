//! Native Wayland extras winit lacks, on its own event queue of winit's connection: drawing tablets (tablet-v2: pens reach
//! a window only through it, e.g. OpenTabletDriver's artist mode), window opacity (alpha-modifier) and pointer warps (pointer-warp).
use wayland_client::{backend::{Backend, ObjectId}, delegate_noop, event_created_child, globals::{registry_queue_init, GlobalListContents}, protocol::{wl_compositor::WlCompositor, wl_region::WlRegion, wl_pointer::{self, WlPointer}, wl_registry::WlRegistry, wl_seat::{self, WlSeat}, wl_surface::WlSurface}, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::{cursor_shape::v1::client::{wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1}, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1},
    alpha_modifier::v1::client::{wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1, wp_alpha_modifier_v1::WpAlphaModifierV1},
    pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1,
    presentation_time::client::{wp_presentation::{self, WpPresentation}, wp_presentation_feedback::{self, Kind, WpPresentationFeedback}},
    tearing_control::v1::client::{wp_tearing_control_manager_v1::WpTearingControlManagerV1, wp_tearing_control_v1::{PresentationHint, WpTearingControlV1}},
    tablet::zv2::client::{zwp_tablet_manager_v2::ZwpTabletManagerV2, zwp_tablet_pad_group_v2::{self, ZwpTabletPadGroupV2}, zwp_tablet_pad_ring_v2::ZwpTabletPadRingV2,
        zwp_tablet_pad_strip_v2::ZwpTabletPadStripV2, zwp_tablet_pad_v2::{self, ZwpTabletPadV2}, zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
        zwp_tablet_tool_v2::{self, ButtonState, ZwpTabletToolV2}, zwp_tablet_v2::ZwpTabletV2}};
use winit::{event::MouseButton, raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle}};

/// A pen event: position on the window (surface units), or a button (the tip is the left one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pen { Move(f64, f64), Button(MouseButton, bool) }

/// Linux input codes of the pen's side buttons, mapped like GTK does (first = right click).
fn pen_button(code: u32) -> Option<MouseButton> {
    match code { 0x14b => Some(MouseButton::Right), 0x14c => Some(MouseButton::Middle), _ => None }
}

struct Data { surface: WlSurface, warp: Option<WpPointerWarpV1>, pointer: Option<WlPointer>,
    /// serial of the pointer's last enter on our surface (a warp needs it)
    enter: Option<u32>,
    /// the pen over our surface with its entry serial; its cursor is hidden (else the arrow); events since the last `poll`
    shapes: Option<WpCursorShapeManagerV1>, pen: Option<(ZwpTabletToolV2, u32)>, hide: bool, out: Vec<Pen>,
    /// the compositor's presentation clock is the monotonic one (what `mono_ns` reads), and the frames shown since `Wl::presented`
    mono: bool, shown: Shown }

/// What became of the frames tracked with `Wl::track_frame`: how many reached the screen and their swap → screen delay (ms, summed and
/// worst), how many of those were shown at a vblank / scanned out without a compositor copy, and how many were replaced before being shown.
#[derive(Default, Clone, Copy, Debug)]
pub struct Shown { pub frames: u32, pub delay: f64, pub worst: f64, pub vsync: u32, pub direct: u32, pub dropped: u32 }

fn mono_ns() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

pub struct Wl { conn: Connection, queue: EventQueue<Data>, data: Data, alpha: Option<WpAlphaModifierSurfaceV1>, compositor: Option<WlCompositor>,
    /// the surface's tearing hint and the one last sent (true: frames may be shown mid-refresh), and the presentation clock
    tearing: Option<WpTearingControlV1>, tears: std::cell::Cell<bool>, presentation: Option<WpPresentation>,
    /// the opacity last sent (the exit fade asks every frame)
    sent: std::cell::Cell<f64> }

impl Wl {
    /// None when the window is not a Wayland one. `egl_tears`: the GL library has its own way to ask for tearing, so the surface's
    /// tearing hint is its to create (a second one is a protocol error).
    pub fn new(w: &winit::window::Window, egl_tears: bool) -> Option<Self> {
        let (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(s)) = (w.display_handle().ok()?.as_raw(), w.window_handle().ok()?.as_raw()) else { return None };
        // winit's own connection (it keeps reading the socket): our objects live on a queue of their own
        let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(d.display.as_ptr().cast()) });
        let surface = WlSurface::from_id(&conn, unsafe { ObjectId::from_ptr(WlSurface::interface(), s.surface.as_ptr().cast()) }.ok()?).ok()?;
        let (globals, mut queue) = registry_queue_init::<Data>(&conn).ok()?;
        let qh = queue.handle();
        let mut data = Data { surface, warp: globals.bind(&qh, 1..=1, ()).ok(), pointer: None, enter: None, shapes: globals.bind(&qh, 1..=1, ()).ok(), pen: None, hide: true, out: Vec::new(), mono: false, shown: Shown::default() };
        let alpha = globals.bind::<WpAlphaModifierV1, _, _>(&qh, 1..=1, ()).ok().map(|m| m.get_surface(&data.surface, &qh, ()));
        // shortcut: one seat, bound once: a seat or tablet manager that appears later is not picked up; upgrade if hotplugged seats matter
        if let Ok(seat) = globals.bind::<WlSeat, _, _>(&qh, 1..=1, ()) {
            if let Ok(m) = globals.bind::<ZwpTabletManagerV2, _, _>(&qh, 1..=1, ()) { m.get_tablet_seat(&seat, &qh, ()); }
        }
        let compositor = globals.bind(&qh, 1..=1, ()).ok();
        // shortcut: with a GL library that takes the hint itself, frames stay vsynced; upgrade by setting its surface attribute
        let tearing = if egl_tears { None } else { globals.bind::<WpTearingControlManagerV1, _, _>(&qh, 1..=1, ()).ok().map(|m| m.get_tearing_control(&data.surface, &qh, ())) };
        let presentation = globals.bind(&qh, 1..=1, ()).ok();
        queue.roundtrip(&mut data).ok()?;
        Some(Self { conn, queue, data, alpha, compositor, tearing, tears: std::cell::Cell::new(false), presentation, sent: std::cell::Cell::new(1.0) })
    }

    /// Pen events since the last call (winit's pump has read the socket by then); `hide`: pens entering the window show no cursor.
    pub fn poll(&mut self, hide: bool) -> Vec<Pen> {
        let _ = self.conn.backend().dispatch_inner_queue();
        let _ = self.queue.dispatch_pending(&mut self.data);
        if std::mem::replace(&mut self.data.hide, hide) != hide { self.data.pen_cursor(&self.queue.handle()) }
        let _ = self.conn.flush();
        std::mem::take(&mut self.data.out)
    }

    /// Window opacity (0..1), applied with the next frame. No-op without the compositor's alpha-modifier.
    pub fn opacity(&self, a: f64) {
        let Some(s) = self.alpha.as_ref().filter(|_| self.sent.replace(a) != a) else { return };
        s.set_multiplier((a.clamp(0.0, 1.0) * u32::MAX as f64) as u32);
        // a surface that calls itself opaque hides what is under it whatever its multiplier, so it is opaque only at full opacity
        // (the window's buffers have an alpha channel for the same reason, see `State::create`)
        if a < 1.0 { self.data.surface.set_opaque_region(None) }
        else if let Some(c) = &self.compositor {
            let r = c.create_region(&self.queue.handle(), ());
            r.add(0, 0, i32::MAX, i32::MAX);
            self.data.surface.set_opaque_region(Some(&r));
            r.destroy();
        }
        let _ = self.conn.flush();
    }

    /// Whether the compositor may show frames as they come, mid-refresh (tearing; it does so for a fullscreen window when its settings
    /// allow), instead of holding each for the next vblank. Applied with the next frame; no-op without the compositor's tearing-control.
    pub fn tearing(&self, on: bool) {
        let Some(t) = self.tearing.as_ref().filter(|_| self.tears.replace(on) != on) else { return };
        t.set_presentation_hint(if on { PresentationHint::Async } else { PresentationHint::Vsync });
    }

    /// Follow the frame about to be swapped to the screen (`presented` reports it).
    pub fn track_frame(&self) {
        if let Some(p) = self.presentation.as_ref().filter(|_| self.data.mono) { p.feedback(&self.data.surface, &self.queue.handle(), mono_ns()); }
    }

    /// The tracked frames since the last call.
    pub fn presented(&mut self) -> Shown { std::mem::take(&mut self.data.shown) }

    /// Ask for the pointer to be put at `p` (surface units); false when the compositor has no pointer-warp or the pointer is elsewhere.
    pub fn warp(&self, p: (f64, f64)) -> bool {
        let (Some(w), Some(ptr), Some(serial)) = (&self.data.warp, &self.data.pointer, self.data.enter) else { return false };
        w.warp_pointer(&self.data.surface, ptr, p.0, p.1, serial);
        self.conn.flush().is_ok()
    }
}

impl Data {
    /// The pen's cursor follows the pointer's: none over the game, the arrow where the OS cursor shows.
    fn pen_cursor(&self, qh: &QueueHandle<Self>) {
        let Some((tool, serial)) = &self.pen else { return };
        if self.hide { tool.set_cursor(*serial, None, 0, 0) }
        // shortcut: without the compositor's cursor-shape the pen keeps whatever cursor it had; upgrade with a themed cursor surface
        else if let Some(m) = &self.shapes { let d = m.get_tablet_tool_v2(tool, qh, ()); d.set_shape(*serial, Shape::Default); d.destroy() }
    }
    fn tool(&mut self, tool: &ZwpTabletToolV2, ev: zwp_tablet_tool_v2::Event, qh: &QueueHandle<Self>) {
        use zwp_tablet_tool_v2::Event as E;
        match ev {
            E::ProximityIn { serial, surface, .. } => {
                self.pen = (surface == self.surface).then(|| (tool.clone(), serial));
                self.pen_cursor(qh)
            }
            E::ProximityOut => self.pen = None,
            _ if self.pen.is_none() => {}
            E::Motion { x, y } => self.out.push(Pen::Move(x, y)),
            E::Down { .. } => self.out.push(Pen::Button(MouseButton::Left, true)),
            E::Up => self.out.push(Pen::Button(MouseButton::Left, false)),
            E::Button { button, state, .. } => if let Some(b) = pen_button(button) { self.out.push(Pen::Button(b, state == WEnum::Value(ButtonState::Pressed))) },
            _ => {}
        }
    }
}

impl Dispatch<ZwpTabletToolV2, ()> for Data {
    fn event(d: &mut Self, tool: &ZwpTabletToolV2, ev: zwp_tablet_tool_v2::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) { d.tool(tool, ev, qh) }
}
impl Dispatch<WlSeat, ()> for Data {
    fn event(d: &mut Self, seat: &WlSeat, ev: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        // our own pointer object, only for the enter serial a warp must quote
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = ev {
            if c.contains(wl_seat::Capability::Pointer) && d.pointer.is_none() && d.warp.is_some() { d.pointer = Some(seat.get_pointer(qh, ())) }
        }
    }
}
impl Dispatch<WlPointer, ()> for Data {
    fn event(d: &mut Self, _: &WlPointer, ev: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            wl_pointer::Event::Enter { serial, surface, .. } => d.enter = (surface == d.surface).then_some(serial),
            wl_pointer::Event::Leave { .. } => d.enter = None,
            _ => {}
        }
    }
}
// tablets and pads are announced whether wanted or not; every object they create needs a handler
impl Dispatch<ZwpTabletSeatV2, ()> for Data {
    fn event(_: &mut Self, _: &ZwpTabletSeatV2, _: zwp_tablet_seat_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    event_created_child!(Data, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, ()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
    ]);
}
impl Dispatch<ZwpTabletPadV2, ()> for Data {
    fn event(_: &mut Self, _: &ZwpTabletPadV2, _: zwp_tablet_pad_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    event_created_child!(Data, ZwpTabletPadV2, [zwp_tablet_pad_v2::EVT_GROUP_OPCODE => (ZwpTabletPadGroupV2, ())]);
}
impl Dispatch<ZwpTabletPadGroupV2, ()> for Data {
    fn event(_: &mut Self, _: &ZwpTabletPadGroupV2, _: zwp_tablet_pad_group_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    event_created_child!(Data, ZwpTabletPadGroupV2, [
        zwp_tablet_pad_group_v2::EVT_RING_OPCODE => (ZwpTabletPadRingV2, ()),
        zwp_tablet_pad_group_v2::EVT_STRIP_OPCODE => (ZwpTabletPadStripV2, ()),
    ]);
}
impl Dispatch<WlRegistry, GlobalListContents> for Data {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<WpPresentation, ()> for Data {
    fn event(d: &mut Self, _: &WpPresentation, ev: wp_presentation::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wp_presentation::Event::ClockId { clk_id } = ev { d.mono = clk_id == libc::CLOCK_MONOTONIC as u32 }
    }
}
/// (user data: the monotonic ns when the frame was swapped)
impl Dispatch<WpPresentationFeedback, u64> for Data {
    fn event(d: &mut Self, _: &WpPresentationFeedback, ev: wp_presentation_feedback::Event, swapped: &u64, _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            wp_presentation_feedback::Event::Presented { tv_sec_hi, tv_sec_lo, tv_nsec, flags, .. } => {
                let at = ((tv_sec_hi as u64) << 32 | tv_sec_lo as u64) * 1_000_000_000 + tv_nsec as u64;
                let (ms, flags) = ((at as f64 - *swapped as f64) / 1e6, flags.into_result().unwrap_or(Kind::empty()));
                let s = &mut d.shown;
                (s.frames, s.delay, s.worst) = (s.frames + 1, s.delay + ms, s.worst.max(ms));
                (s.vsync, s.direct) = (s.vsync + flags.contains(Kind::Vsync) as u32, s.direct + flags.contains(Kind::ZeroCopy) as u32);
            }
            wp_presentation_feedback::Event::Discarded => d.shown.dropped += 1,
            _ => {}
        }
    }
}
delegate_noop!(Data: WpTearingControlManagerV1);
delegate_noop!(Data: WpTearingControlV1);
delegate_noop!(Data: ignore ZwpTabletV2);
delegate_noop!(Data: ignore ZwpTabletPadRingV2);
delegate_noop!(Data: ignore ZwpTabletPadStripV2);
delegate_noop!(Data: ZwpTabletManagerV2);
delegate_noop!(Data: WpAlphaModifierV1);
delegate_noop!(Data: WpAlphaModifierSurfaceV1);
delegate_noop!(Data: WpPointerWarpV1);
delegate_noop!(Data: WlCompositor);
delegate_noop!(Data: WlRegion);
delegate_noop!(Data: WpCursorShapeManagerV1);
delegate_noop!(Data: WpCursorShapeDeviceV1);

#[test]
fn pen_side_buttons() {
    assert_eq!(pen_button(0x14b), Some(MouseButton::Right));
    assert_eq!(pen_button(0x14c), Some(MouseButton::Middle));
    assert_eq!(pen_button(0x110), None);
}
