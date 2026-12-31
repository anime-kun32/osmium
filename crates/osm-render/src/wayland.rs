//! Native Wayland extras winit lacks, on its own event queue of winit's connection: drawing tablets (tablet-v2: pens reach
//! a window only through it, e.g. OpenTabletDriver's artist mode), window opacity (alpha-modifier), pointer warps (pointer-warp) and
//! files dragged onto the window (wl_data_device: winit has no drag & drop on Wayland), and the surface's colour description for HDR
//! output (color-management: scRGB).
use wayland_client::{
    backend::{Backend, ObjectId},
    delegate_noop, event_created_child,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_compositor::WlCompositor,
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_pointer::{self, WlPointer},
        wl_region::WlRegion,
        wl_registry::WlRegistry,
        wl_seat::{self, WlSeat},
        wl_surface::WlSurface,
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::wp::{
    alpha_modifier::v1::client::{
        wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
        wp_alpha_modifier_v1::WpAlphaModifierV1,
    },
    color_management::v1::client::{
        wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
        wp_color_management_surface_v1::WpColorManagementSurfaceV1,
        wp_color_manager_v1::{self, WpColorManagerV1},
        wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
        wp_image_description_v1::{self, WpImageDescriptionV1},
    },
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    pointer_constraints::zv1::client::{
        zwp_confined_pointer_v1::ZwpConfinedPointerV1,
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
    },
    pointer_warp::v1::client::wp_pointer_warp_v1::WpPointerWarpV1,
    presentation_time::client::{
        wp_presentation::{self, WpPresentation},
        wp_presentation_feedback::{self, Kind, WpPresentationFeedback},
    },
    tablet::zv2::client::{
        zwp_tablet_manager_v2::ZwpTabletManagerV2,
        zwp_tablet_pad_group_v2::{self, ZwpTabletPadGroupV2},
        zwp_tablet_pad_ring_v2::ZwpTabletPadRingV2,
        zwp_tablet_pad_strip_v2::ZwpTabletPadStripV2,
        zwp_tablet_pad_v2::{self, ZwpTabletPadV2},
        zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
        zwp_tablet_tool_v2::{self, ButtonState, ZwpTabletToolV2},
        zwp_tablet_v2::ZwpTabletV2,
    },
    tearing_control::v1::client::{
        wp_tearing_control_manager_v1::WpTearingControlManagerV1,
        wp_tearing_control_v1::{PresentationHint, WpTearingControlV1},
    },
};
use winit::{
    event::MouseButton,
    raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle},
};

/// A pen event: position on the window (surface units), a button (the tip is the left one), or the pen is no longer over the window
/// (moved off it or lifted out of range; what it held is released first).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pen {
    Move(f64, f64),
    Button(MouseButton, bool),
    Leave,
}

/// Linux input codes of the pen's side buttons, mapped like GTK does (first = right click), and of a tablet mouse's buttons.
fn pen_button(code: u32) -> Option<MouseButton> {
    match code {
        0x110 => Some(MouseButton::Left),
        0x111 | 0x14b => Some(MouseButton::Right),
        0x112 | 0x14c => Some(MouseButton::Middle),
        0x113 | 0x116 | 0x149 => Some(MouseButton::Back),
        0x114 | 0x115 => Some(MouseButton::Forward),
        _ => None,
    }
}

struct Data {
    surface: WlSurface,
    warp: Option<WpPointerWarpV1>,
    pointer: Option<WlPointer>,
    /// serial of the pointer's last enter on our surface (a warp needs it)
    enter: Option<u32>,
    /// the pen over our surface with its entry serial; its cursor is hidden (else the arrow); events since the last `poll`
    shapes: Option<WpCursorShapeManagerV1>,
    pen: Option<(ZwpTabletToolV2, u32)>,
    hide: bool,
    out: Vec<Pen>,
    /// the buttons that pen holds down
    held: Vec<MouseButton>,
    /// the compositor's presentation clock is the monotonic one (what `mono_ns` reads), and the frames shown since `Wl::presented`
    mono: bool,
    shown: Shown,
    /// when the last tracked frame reached the screen (monotonic ns; 0: none yet)
    last_shown: u64,
    /// the drag over our surface (an offer with a file list), the clipboard's offer (replaced as it changes), files dropped since `drops`
    drag: Option<WlDataOffer>,
    selection: Option<WlDataOffer>,
    drops: Vec<std::path::PathBuf>,
    /// the colour manager's supported features and rendering intents, and whether the last image description asked for is ready
    color_features: Vec<u32>,
    color_intents: Vec<u32>,
    desc_ready: Option<bool>,
    /// the output's preferred description changed (ask again); its reference and peak luminance (cd/m²) as they arrive
    pref_dirty: bool,
    pref_lum: (u32, u32),
}

/// What became of the frames tracked with `Wl::track_frame`: how many reached the screen and their swap → screen delay (ms, summed and
/// worst), how many of those were shown at a vblank / scanned out without a compositor copy, and how many were replaced before being shown.
#[derive(Default, Clone, Copy, Debug)]
pub struct Shown {
    pub frames: u32,
    pub delay: f64,
    pub worst: f64,
    pub vsync: u32,
    pub direct: u32,
    pub dropped: u32,
}

/// With frames tracked, a wait this long (ms) is reported as a freeze.
pub const FREEZE_MS: f64 = 50.0;

/// Prints a freeze with the time of day, to match it with the compositor's and driver's logs.
pub fn report_freeze(what: &str) {
    let t = osm_assets::local_now();
    eprintln!(
        "FREEZE {:02}:{:02}:{:02} {what}",
        t.hour, t.minute, t.second
    );
}

fn mono_ns() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

pub struct Wl {
    conn: Connection,
    queue: EventQueue<Data>,
    data: Data,
    alpha: Option<WpAlphaModifierSurfaceV1>,
    compositor: Option<WlCompositor>,
    /// pointer-constraints, and the pointer's confinement to a region of the surface while one is asked for
    constraints: Option<ZwpPointerConstraintsV1>,
    confined: Option<ZwpConfinedPointerV1>,
    /// the surface's tearing hint and the one last sent (true: frames may be shown mid-refresh), and the presentation clock
    tearing: Option<WpTearingControlV1>,
    tears: std::cell::Cell<bool>,
    presentation: Option<WpPresentation>,
    /// the opacity last sent (the exit fade asks every frame)
    sent: std::cell::Cell<f64>,
    /// the colour manager, and the surface's colour-management object once it has a description (dropping it would reset it)
    color: Option<WpColorManagerV1>,
    color_surface: Option<WpColorManagementSurfaceV1>,
    /// the surface's preferred-description feedback: the screen's SDR white and peak luminance (`gpu::set_screen_luminance`)
    feedback: Option<WpColorManagementSurfaceFeedbackV1>,
}

impl Wl {
    /// None when the window is not a Wayland one. `egl_tears`: the GL library has its own way to ask for tearing, so the surface's
    /// tearing hint is its to create (a second one is a protocol error).
    pub fn new(w: &winit::window::Window, egl_tears: bool) -> Option<Self> {
        let (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(s)) = (
            w.display_handle().ok()?.as_raw(),
            w.window_handle().ok()?.as_raw(),
        ) else {
            return None;
        };
        // winit's own connection (it keeps reading the socket): our objects live on a queue of their own
        let conn = Connection::from_backend(unsafe {
            Backend::from_foreign_display(d.display.as_ptr().cast())
        });
        let surface = WlSurface::from_id(
            &conn,
            unsafe { ObjectId::from_ptr(WlSurface::interface(), s.surface.as_ptr().cast()) }
                .ok()?,
        )
        .ok()?;
        let (globals, mut queue) = registry_queue_init::<Data>(&conn).ok()?;
        let qh = queue.handle();
        let warp: Option<WpPointerWarpV1> = globals.bind(&qh, 1..=1, ()).ok();
        let constraints: Option<ZwpPointerConstraintsV1> = globals.bind(&qh, 1..=1, ()).ok();
        let mut data = Data {
            surface,
            warp,
            pointer: None,
            enter: None,
            shapes: globals.bind(&qh, 1..=1, ()).ok(),
            pen: None,
            hide: true,
            out: Vec::new(),
            held: Vec::new(),
            mono: false,
            shown: Shown::default(),
            last_shown: 0,
            drag: None,
            selection: None,
            drops: Vec::new(),
            color_features: vec![],
            color_intents: vec![],
            desc_ready: None,
            pref_dirty: false,
            pref_lum: (0, 0),
        };
        let alpha = globals
            .bind::<WpAlphaModifierV1, _, _>(&qh, 1..=1, ())
            .ok()
            .map(|m| m.get_surface(&data.surface, &qh, ()));
        // shortcut: one seat, bound once: a seat or tablet manager that appears later is not picked up; upgrade if hotplugged seats matter
        if let Ok(seat) = globals.bind::<WlSeat, _, _>(&qh, 1..=1, ()) {
            if let Ok(m) = globals.bind::<ZwpTabletManagerV2, _, _>(&qh, 1..=1, ()) {
                m.get_tablet_seat(&seat, &qh, ());
            }
            if let Ok(m) = globals.bind::<WlDataDeviceManager, _, _>(&qh, 3..=3, ()) {
                m.get_data_device(&seat, &qh, ());
            }
        }
        let compositor = globals.bind(&qh, 1..=1, ()).ok();
        // shortcut: with a GL library that takes the hint itself, frames stay vsynced; upgrade by setting its surface attribute
        let tearing = if egl_tears {
            None
        } else {
            globals
                .bind::<WpTearingControlManagerV1, _, _>(&qh, 1..=1, ())
                .ok()
                .map(|m| m.get_tearing_control(&data.surface, &qh, ()))
        };
        let presentation = globals.bind(&qh, 1..=1, ()).ok();
        let color = globals.bind::<WpColorManagerV1, _, _>(&qh, 1..=1, ()).ok();
        queue.roundtrip(&mut data).ok()?;
        // the screen's luminances (SDR white, peak) whatever the surface's description: the hit object brightness's nits and HDR's headroom
        let feedback = color.as_ref().map(|m| {
            let f = m.get_surface_feedback(&data.surface, &qh, ());
            f.get_preferred(&qh, 1u8);
            f
        });
        Some(Self {
            conn,
            queue,
            data,
            alpha,
            compositor,
            constraints,
            confined: None,
            tearing,
            tears: std::cell::Cell::new(false),
            presentation,
            sent: std::cell::Cell::new(1.0),
            color,
            color_surface: None,
            feedback,
        })
    }

    /// The compositor takes scRGB surfaces (linear, sRGB primaries, 1.0 = 80 nits, reference white 203 nits) with the perceptual intent.
    pub fn scrgb_supported(&self) -> bool {
        use wp_color_manager_v1::{Feature, RenderIntent};
        self.color.is_some()
            && self
                .data
                .color_features
                .contains(&(Feature::WindowsScrgb as u32))
            && self
                .data
                .color_intents
                .contains(&(RenderIntent::Perceptual as u32))
    }

    /// Describe the surface as scRGB from its next frame on (its buffers must be floating point); false when the compositor refused.
    pub fn set_scrgb(&mut self) -> bool {
        let Some(m) = self
            .color
            .as_ref()
            .filter(|_| self.scrgb_supported() && self.color_surface.is_none())
        else {
            return false;
        };
        let qh = self.queue.handle();
        let desc = m.create_windows_scrgb(&qh, 0u8);
        self.data.desc_ready = None;
        // (KWin answers at once; the description may only be used once it is ready)
        for _ in 0..10 {
            if self.data.desc_ready.is_some() || self.queue.roundtrip(&mut self.data).is_err() {
                break;
            }
        }
        let ok = self.data.desc_ready == Some(true);
        if ok {
            let s = m.get_surface(&self.data.surface, &qh, ());
            s.set_image_description(&desc, wp_color_manager_v1::RenderIntent::Perceptual);
            self.color_surface = Some(s);
        }
        desc.destroy();
        let _ = self.conn.flush();
        ok
    }

    /// Pen events since the last call (winit's pump has read the socket by then); `hide`: pens entering the window show no cursor.
    pub fn poll(&mut self, hide: bool) -> Vec<Pen> {
        let _ = self.conn.backend().dispatch_inner_queue();
        let _ = self.queue.dispatch_pending(&mut self.data);
        if std::mem::take(&mut self.data.pref_dirty) {
            if let Some(f) = &self.feedback {
                f.get_preferred(&self.queue.handle(), 1u8);
            }
        }
        // the confinement held a pointer that is gone; the next one's enter asks for it again
        if self.data.pointer.is_none() {
            if let Some(p) = self.confined.take() {
                p.destroy()
            }
        }
        if std::mem::replace(&mut self.data.hide, hide) != hide {
            self.data.pen_cursor(&self.queue.handle())
        }
        let _ = self.conn.flush();
        std::mem::take(&mut self.data.out)
    }

    /// The mouse pointer (not a pen) is over the window.
    pub fn pointer_inside(&self) -> bool {
        self.data.enter.is_some()
    }

    /// Files dropped on the window since the last call (read by `poll`).
    pub fn drops(&mut self) -> Vec<std::path::PathBuf> {
        std::mem::take(&mut self.data.drops)
    }

    /// Window opacity (0..1), applied with the next frame. No-op without the compositor's alpha-modifier.
    pub fn opacity(&self, a: f64) {
        let Some(s) = self.alpha.as_ref().filter(|_| self.sent.replace(a) != a) else {
            return;
        };
        s.set_multiplier((a.clamp(0.0, 1.0) * u32::MAX as f64) as u32);
        // a surface that calls itself opaque hides what is under it whatever its multiplier, so it is opaque only at full opacity
        // (the window's buffers have an alpha channel for the same reason, see `State::create`)
        if a < 1.0 {
            self.data.surface.set_opaque_region(None)
        } else if let Some(c) = &self.compositor {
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
        let Some(t) = self
            .tearing
            .as_ref()
            .filter(|_| self.tears.replace(on) != on)
        else {
            return;
        };
        t.set_presentation_hint(if on {
            PresentationHint::Async
        } else {
            PresentationHint::Vsync
        });
    }

    /// Follow the frame about to be swapped to the screen (`presented` reports it).
    pub fn track_frame(&self) {
        if let Some(p) = self.presentation.as_ref().filter(|_| self.data.mono) {
            p.feedback(&self.data.surface, &self.queue.handle(), mono_ns());
        }
    }

    /// The tracked frames since the last call.
    pub fn presented(&mut self) -> Shown {
        std::mem::take(&mut self.data.shown)
    }

    /// Ask for the pointer to be put at `p` (surface units); false when the compositor has no pointer-warp or the pointer is elsewhere.
    pub fn warp(&self, p: (f64, f64)) -> bool {
        let (Some(w), Some(ptr), Some(serial)) =
            (&self.data.warp, &self.data.pointer, self.data.enter)
        else {
            return false;
        };
        w.warp_pointer(&self.data.surface, ptr, p.0, p.1, serial);
        self.conn.flush().is_ok()
    }
}

impl Wl {
    /// The compositor can confine the pointer to a region of the window (`confine`); else winit's whole-window confine is used.
    pub fn can_confine(&self) -> bool {
        self.constraints.is_some() && self.compositor.is_some()
    }

    /// Keep the pointer inside `r` (x, y, w, h in surface units) or let it go. The confinement lasts across focus changes (the
    /// compositor resumes it when the pointer comes back); a new rect applies with the surface's next commit.
    /// shortcut: before the seat reports a pointer nothing is confined; the next change of focus or area applies it.
    pub fn confine(&mut self, r: Option<(i32, i32, i32, i32)>) {
        let (Some(c), Some(comp)) = (&self.constraints, &self.compositor) else {
            return;
        };
        let qh = self.queue.handle();
        match r {
            None => {
                if let Some(p) = self.confined.take() {
                    p.destroy()
                }
            }
            Some((x, y, w, h)) => {
                let Some(ptr) = &self.data.pointer else {
                    return;
                };
                let region = comp.create_region(&qh, ());
                region.add(x, y, w, h);
                match &self.confined {
                    Some(p) => p.set_region(Some(&region)),
                    None => {
                        self.confined = Some(c.confine_pointer(
                            &self.data.surface,
                            ptr,
                            Some(&region),
                            Lifetime::Persistent,
                            &qh,
                            (),
                        ))
                    }
                }
                region.destroy();
            }
        }
        let _ = self.conn.flush();
    }
}

impl Data {
    /// The pen's cursor follows the pointer's: none over the game, the arrow where the OS cursor shows.
    fn pen_cursor(&self, qh: &QueueHandle<Self>) {
        let Some((tool, serial)) = &self.pen else {
            return;
        };
        if self.hide {
            tool.set_cursor(*serial, None, 0, 0)
        }
        // shortcut: without the compositor's cursor-shape the pen keeps whatever cursor it had; upgrade with a themed cursor surface
        else if let Some(m) = &self.shapes {
            let d = m.get_tablet_tool_v2(tool, qh, ());
            d.set_shape(*serial, Shape::Default);
            d.destroy()
        }
    }
    /// The pen left the window: a release may never come (the protocol allows that), so nothing stays held.
    fn pen_leaves(&mut self) {
        if self.pen.take().is_none() {
            return;
        }
        self.out
            .extend(self.held.drain(..).map(|b| Pen::Button(b, false)));
        self.out.push(Pen::Leave);
    }
    fn button(&mut self, b: MouseButton, down: bool) {
        self.held.retain(|h| *h != b);
        if down {
            self.held.push(b)
        }
        self.out.push(Pen::Button(b, down));
    }
    fn tool(
        &mut self,
        tool: &ZwpTabletToolV2,
        ev: zwp_tablet_tool_v2::Event,
        qh: &QueueHandle<Self>,
    ) {
        use zwp_tablet_tool_v2::Event as E;
        let current = self.pen.as_ref().is_some_and(|p| p.0 == *tool);
        match ev {
            E::ProximityIn {
                serial, surface, ..
            } if surface == self.surface => {
                if !current {
                    self.pen_leaves()
                }
                self.pen = Some((tool.clone(), serial));
                self.pen_cursor(qh)
            }
            E::Removed => {
                if current {
                    self.pen_leaves()
                }
                tool.destroy()
            }
            // (another pen's, or this one's over a window decoration)
            _ if !current => {}
            E::ProximityIn { .. } | E::ProximityOut => self.pen_leaves(),
            E::Motion { x, y } => self.out.push(Pen::Move(x, y)),
            E::Down { .. } => self.button(MouseButton::Left, true),
            E::Up => self.button(MouseButton::Left, false),
            E::Button { button, state, .. } => {
                if let Some(b) = pen_button(button) {
                    self.button(b, state == WEnum::Value(ButtonState::Pressed))
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WpColorManagerV1, ()> for Data {
    fn event(
        d: &mut Self,
        _: &WpColorManagerV1,
        ev: wp_color_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            wp_color_manager_v1::Event::SupportedFeature {
                feature: WEnum::Value(f),
            } => d.color_features.push(f as u32),
            wp_color_manager_v1::Event::SupportedIntent {
                render_intent: WEnum::Value(i),
            } => d.color_intents.push(i as u32),
            _ => {}
        }
    }
}
/// user data: 0 our scRGB description (waited for), 1 the output's preferred one (its information read once ready)
impl Dispatch<WpImageDescriptionV1, u8> for Data {
    fn event(
        d: &mut Self,
        desc: &WpImageDescriptionV1,
        ev: wp_image_description_v1::Event,
        kind: &u8,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use wp_image_description_v1::Event as E;
        match (ev, *kind) {
            (E::Ready { .. } | E::Ready2 { .. }, 0) => d.desc_ready = Some(true),
            (E::Failed { .. }, 0) => d.desc_ready = Some(false),
            (E::Ready { .. } | E::Ready2 { .. }, _) => {
                d.pref_lum = (0, 0);
                desc.get_information(qh, ());
                desc.destroy()
            }
            (_, _) => {}
        }
    }
}
impl Dispatch<WpImageDescriptionInfoV1, ()> for Data {
    fn event(
        d: &mut Self,
        _: &WpImageDescriptionInfoV1,
        ev: wp_image_description_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wp_image_description_info_v1::Event as E;
        match ev {
            E::Luminances { reference_lum, .. } => d.pref_lum.0 = reference_lum,
            E::TargetLuminance { max_lum, .. } => d.pref_lum.1 = max_lum,
            E::Done => {
                if d.pref_lum.0 > 0 && d.pref_lum.1 > 0 {
                    crate::gpu::set_screen_luminance(d.pref_lum.0 as f32, d.pref_lum.1 as f32);
                }
            }
            _ => {}
        }
    }
}
impl Dispatch<WpColorManagementSurfaceFeedbackV1, ()> for Data {
    fn event(
        d: &mut Self,
        _: &WpColorManagementSurfaceFeedbackV1,
        ev: wp_color_management_surface_feedback_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(
            ev,
            wp_color_management_surface_feedback_v1::Event::PreferredChanged { .. }
                | wp_color_management_surface_feedback_v1::Event::PreferredChanged2 { .. }
        ) {
            d.pref_dirty = true
        }
    }
}
delegate_noop!(Data: ignore WpColorManagementSurfaceV1);

impl Dispatch<ZwpTabletToolV2, ()> for Data {
    fn event(
        d: &mut Self,
        tool: &ZwpTabletToolV2,
        ev: zwp_tablet_tool_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        d.tool(tool, ev, qh)
    }
}
impl Dispatch<WlSeat, ()> for Data {
    fn event(
        d: &mut Self,
        seat: &WlSeat,
        ev: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        // our own pointer object: the enter serial a warp must quote, and what a confinement holds
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(c),
        } = ev
        {
            // (a pointer object is dead once the seat has lost its last mouse, whatever is plugged in later)
            if !c.contains(wl_seat::Capability::Pointer) {
                (d.pointer, d.enter) = (None, None)
            } else if d.pointer.is_none() {
                d.pointer = Some(seat.get_pointer(qh, ()))
            }
        }
    }
}
impl Dispatch<WlPointer, ()> for Data {
    fn event(
        d: &mut Self,
        p: &WlPointer,
        ev: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if d.pointer.as_ref() != Some(p) {
            return;
        }
        match ev {
            wl_pointer::Event::Enter {
                serial, surface, ..
            } => d.enter = (surface == d.surface).then_some(serial),
            wl_pointer::Event::Leave { .. } => d.enter = None,
            _ => {}
        }
    }
}
// tablets and pads are announced whether wanted or not; every object they create needs a handler
impl Dispatch<ZwpTabletSeatV2, ()> for Data {
    fn event(
        _: &mut Self,
        _: &ZwpTabletSeatV2,
        _: zwp_tablet_seat_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    event_created_child!(Data, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, ()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
    ]);
}
impl Dispatch<ZwpTabletPadV2, ()> for Data {
    fn event(
        _: &mut Self,
        _: &ZwpTabletPadV2,
        _: zwp_tablet_pad_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    event_created_child!(Data, ZwpTabletPadV2, [zwp_tablet_pad_v2::EVT_GROUP_OPCODE => (ZwpTabletPadGroupV2, ())]);
}
impl Dispatch<ZwpTabletPadGroupV2, ()> for Data {
    fn event(
        _: &mut Self,
        _: &ZwpTabletPadGroupV2,
        _: zwp_tablet_pad_group_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    event_created_child!(Data, ZwpTabletPadGroupV2, [
        zwp_tablet_pad_group_v2::EVT_RING_OPCODE => (ZwpTabletPadRingV2, ()),
        zwp_tablet_pad_group_v2::EVT_STRIP_OPCODE => (ZwpTabletPadStripV2, ()),
    ]);
}
impl Dispatch<WlRegistry, GlobalListContents> for Data {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WpPresentation, ()> for Data {
    fn event(
        d: &mut Self,
        _: &WpPresentation,
        ev: wp_presentation::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = ev {
            d.mono = clk_id == libc::CLOCK_MONOTONIC as u32
        }
    }
}
/// (user data: the monotonic ns when the frame was swapped)
impl Dispatch<WpPresentationFeedback, u64> for Data {
    fn event(
        d: &mut Self,
        _: &WpPresentationFeedback,
        ev: wp_presentation_feedback::Event,
        swapped: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            wp_presentation_feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                flags,
                ..
            } => {
                let at =
                    ((tv_sec_hi as u64) << 32 | tv_sec_lo as u64) * 1_000_000_000 + tv_nsec as u64;
                let (ms, flags) = (
                    (at as f64 - *swapped as f64) / 1e6,
                    flags.into_result().unwrap_or(Kind::empty()),
                );
                let gap = at.saturating_sub(std::mem::replace(&mut d.last_shown, at)) as f64 / 1e6;
                if gap >= FREEZE_MS && gap < at as f64 / 1e6 {
                    report_freeze(&format!("screen: no new frame shown for {gap:.0} ms (this one waited {ms:.0} ms after its swap)"))
                }
                let s = &mut d.shown;
                (s.frames, s.delay, s.worst) = (s.frames + 1, s.delay + ms, s.worst.max(ms));
                (s.vsync, s.direct) = (
                    s.vsync + flags.contains(Kind::Vsync) as u32,
                    s.direct + flags.contains(Kind::ZeroCopy) as u32,
                );
            }
            wp_presentation_feedback::Event::Discarded => d.shown.dropped += 1,
            _ => {}
        }
    }
}
const URI_LIST: &str = "text/uri-list";

impl Data {
    /// The dropped offer's file list: read through a pipe (the source writes it, then closes its end), then the drop is done.
    fn take_drop(&mut self, conn: &Connection) {
        let Some(offer) = self.drag.take() else {
            return;
        };
        if let Ok((mut r, w)) = std::io::pipe() {
            use std::os::fd::AsFd;
            offer.receive(URI_LIST.into(), w.as_fd());
            drop(w);
            let _ = conn.flush();
            let mut list = String::new();
            // shortcut: blocks the event thread until the source finishes writing (a list of paths, instant for file managers); upgrade to a
            // non-blocking read if a slow source shows up
            if std::io::Read::read_to_string(&mut r, &mut list).is_ok() {
                self.drops.extend(uri_list(&list))
            }
        }
        offer.finish();
        offer.destroy();
    }
}

/// The local files of a `text/uri-list` (`file://` URIs with an empty or `localhost` host, percent-encoded); comments and other URIs skipped.
fn uri_list(list: &str) -> Vec<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    list.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.strip_prefix("file://"))
        .filter_map(|l| {
            l.strip_prefix("localhost")
                .or(Some(l))
                .filter(|p| p.starts_with('/'))
        })
        .map(|p| {
            let (b, mut out, mut i) = (p.as_bytes(), Vec::new(), 0);
            while i < b.len() {
                match (
                    b[i],
                    b.get(i + 1..i + 3)
                        .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()),
                ) {
                    (b'%', Some(v)) => {
                        out.push(v);
                        i += 3
                    }
                    (c, _) => {
                        out.push(c);
                        i += 1
                    }
                }
            }
            std::ffi::OsString::from_vec(out).into()
        })
        .collect()
}

impl Dispatch<WlDataDevice, ()> for Data {
    fn event(
        d: &mut Self,
        _: &WlDataDevice,
        ev: wl_data_device::Event,
        _: &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_device::Event as E;
        match ev {
            E::Enter {
                serial,
                surface,
                id,
                ..
            } => {
                if let Some(old) = d.drag.take() {
                    old.destroy()
                }
                let Some(offer) = id else { return };
                let files = surface == d.surface
                    && offer
                        .data::<std::sync::Mutex<Vec<String>>>()
                        .is_some_and(|m| m.lock().unwrap().iter().any(|t| t == URI_LIST));
                // accepted as a copy (the source keeps its files); anything else is refused
                offer.accept(serial, files.then(|| URI_LIST.into()));
                if files {
                    offer.set_actions(DndAction::Copy, DndAction::Copy);
                    d.drag = Some(offer)
                } else {
                    offer.destroy()
                }
            }
            E::Leave => {
                if let Some(o) = d.drag.take() {
                    o.destroy()
                }
            }
            E::Drop => d.take_drop(conn),
            E::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut d.selection, id) {
                    old.destroy()
                }
            }
            _ => {}
        }
    }
    event_created_child!(Data, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Default::default())]);
}
/// (user data: the offer's types, announced before it is used)
impl Dispatch<WlDataOffer, std::sync::Mutex<Vec<String>>> for Data {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        ev: wl_data_offer::Event,
        types: &std::sync::Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = ev {
            types.lock().unwrap().push(mime_type)
        }
    }
}
delegate_noop!(Data: WlDataDeviceManager);
delegate_noop!(Data: WpTearingControlManagerV1);
delegate_noop!(Data: WpTearingControlV1);
delegate_noop!(Data: ignore ZwpTabletV2);
delegate_noop!(Data: ignore ZwpTabletPadRingV2);
delegate_noop!(Data: ignore ZwpTabletPadStripV2);
delegate_noop!(Data: ZwpTabletManagerV2);
delegate_noop!(Data: WpAlphaModifierV1);
delegate_noop!(Data: WpAlphaModifierSurfaceV1);
delegate_noop!(Data: WpPointerWarpV1);
delegate_noop!(Data: ZwpPointerConstraintsV1);
delegate_noop!(Data: ignore ZwpConfinedPointerV1);
delegate_noop!(Data: WlCompositor);
delegate_noop!(Data: WlRegion);
delegate_noop!(Data: WpCursorShapeManagerV1);
delegate_noop!(Data: WpCursorShapeDeviceV1);

#[test]
fn uri_lists() {
    assert_eq!(uri_list("# comment\r\nfile:///home/a/My%20Map.osz\r\nfile://localhost/tmp/x.osk\r\nhttps://e.com/y\r\n"),
        vec![std::path::PathBuf::from("/home/a/My Map.osz"), "/tmp/x.osk".into()]);
}

#[test]
fn pen_side_buttons() {
    assert_eq!(pen_button(0x14b), Some(MouseButton::Right));
    assert_eq!(pen_button(0x14c), Some(MouseButton::Middle));
    assert_eq!(pen_button(0x149), Some(MouseButton::Back));
    assert_eq!(pen_button(0x110), Some(MouseButton::Left));
    assert_eq!(pen_button(0x140), None);
}
