//! Android's output. AAudio (through cpal) where it works well, Android 8.1 (API 27) on; OpenSL ES elsewhere: older systems, Android
//! 8.0 (whose AAudio has known glitches, so Google's own Oboe library skips it there too), a device AAudio fails to open, and
//! compatibility mode. Builds without the `aaudio` feature use OpenSL ES alone (cpal's AAudio needs libaaudio, Android 8.0+, to load).
//!
//! OpenSL ES plays an Android simple buffer queue of 16-bit stereo buffers at the mixer's 44.1 kHz; its callback refills each buffer as it
//! finishes, like a cpal callback. The lag is the queued buffers plus the latency the system reports for the player's AudioTrack.

use super::{AtomicU64, Clock, Feed, RATE};
use std::ffi::{c_char, c_void};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// buffers in the queue and frames per buffer (11.6 ms each, ~35 ms queued)
// shortcut: not tuned on a device, and not on the system's fast (low-latency) track, which needs its native rate and buffer size
// (AudioManager's PROPERTY_OUTPUT_SAMPLE_RATE / FRAMES_PER_BUFFER, over JNI); do that if the delay or crackling shows up on a phone
const BUFFERS: usize = 3;
const FRAMES: usize = 512;
/// the output's delay past the queue when the system doesn't report it (a typical non-fast-track figure); the offset options correct the rest
const FALLBACK_LATENCY_MS: f64 = 40.0;

/// Android API level (Android 8.0 = 26).
#[cfg(feature = "aaudio")]
fn api_level() -> u32 {
    extern "C" { fn __system_property_get(name: *const c_char, value: *mut c_char) -> std::ffi::c_int; }
    let mut v = [0u8; 92];
    let n = unsafe { __system_property_get(c"ro.build.version.sdk".as_ptr(), v.as_mut_ptr().cast()) };
    std::str::from_utf8(&v[..n.clamp(0, 92) as usize]).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

pub(super) fn open_stream(feed: Arc<Mutex<Feed>>, t0: Instant, lag: (Arc<AtomicU64>, bool)) -> Option<Box<dyn std::any::Any>> {
    #[cfg(feature = "aaudio")]
    if api_level() >= 27 && !super::COMPAT.load(std::sync::atomic::Ordering::Relaxed) {
        if let Some(s) = super::open_cpal(feed.clone(), t0, lag.clone()) { return Some(Box::new(s)) }
    }
    unsafe { open(feed, t0, lag) }.map(|s| Box::new(s) as Box<dyn std::any::Any>)
}

// --- OpenSL ES, the parts used (SLES/OpenSLES.h, OpenSLES_Android.h). An interface is a pointer to a pointer to its table of functions.

type SLresult = u32;
type Itf<T> = *const *const T;
const OK: SLresult = 0;
const FALSE: u32 = 0;
const TRUE: u32 = 1;
const DATALOCATOR_OUTPUTMIX: u32 = 0x4;
const DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE: u32 = 0x800007BD;
const DATAFORMAT_PCM: u32 = 0x2;
const SPEAKER_FRONT_LEFT: u32 = 0x1;
const SPEAKER_FRONT_RIGHT: u32 = 0x2;
const BYTEORDER_LITTLEENDIAN: u32 = 0x2;
const PLAYSTATE_STOPPED: u32 = 1;
const PLAYSTATE_PLAYING: u32 = 3;

#[repr(C)]
struct ObjectItf {
    realize: unsafe extern "C" fn(Itf<ObjectItf>, u32) -> SLresult,
    resume: usize,
    get_state: usize,
    get_interface: unsafe extern "C" fn(Itf<ObjectItf>, *const c_void, *mut c_void) -> SLresult,
    register_callback: usize,
    abort_async_operation: usize,
    destroy: unsafe extern "C" fn(Itf<ObjectItf>),
}

#[repr(C)]
struct EngineItf {
    create_led_device: usize,
    create_vibra_device: usize,
    create_audio_player: unsafe extern "C" fn(Itf<EngineItf>, *mut Itf<ObjectItf>, *const DataPair, *const DataPair, u32, *const *const c_void, *const u32) -> SLresult,
    create_audio_recorder: usize,
    create_midi_player: usize,
    create_listener: usize,
    create_3d_group: usize,
    create_output_mix: unsafe extern "C" fn(Itf<EngineItf>, *mut Itf<ObjectItf>, u32, *const *const c_void, *const u32) -> SLresult,
}

#[repr(C)]
struct PlayItf { set_play_state: unsafe extern "C" fn(Itf<PlayItf>, u32) -> SLresult }

type QueueCallback = unsafe extern "C" fn(Itf<QueueItf>, *mut c_void);
#[repr(C)]
struct QueueItf {
    enqueue: unsafe extern "C" fn(Itf<QueueItf>, *const c_void, u32) -> SLresult,
    clear: usize,
    get_state: usize,
    register_callback: unsafe extern "C" fn(Itf<QueueItf>, QueueCallback, *mut c_void) -> SLresult,
}

#[repr(C)]
struct ConfigItf {
    set_configuration: usize,
    get_configuration: unsafe extern "C" fn(Itf<ConfigItf>, *const c_char, *mut u32, *mut c_void) -> SLresult,
}

/// SLDataSource / SLDataSink: a locator and a format
#[repr(C)]
struct DataPair { locator: *const c_void, format: *const c_void }
#[repr(C)]
struct QueueLocator { kind: u32, buffers: u32 }
#[repr(C)]
struct MixLocator { kind: u32, mix: Itf<ObjectItf> }
#[repr(C)]
struct PcmFormat { kind: u32, channels: u32, millihertz: u32, bits: u32, container: u32, channel_mask: u32, byte_order: u32 }

#[link(name = "OpenSLES")]
extern "C" {
    fn slCreateEngine(engine: *mut Itf<ObjectItf>, options: u32, option_list: *const c_void, n: u32, ids: *const *const c_void, required: *const u32) -> SLresult;
    static SL_IID_ENGINE: *const c_void;
    static SL_IID_PLAY: *const c_void;
    static SL_IID_ANDROIDSIMPLEBUFFERQUEUE: *const c_void;
    static SL_IID_ANDROIDCONFIGURATION: *const c_void;
}

/// The engine and output mix, made once and kept (Android allows one engine object per process).
struct Global { engine: Itf<EngineItf>, mix: Itf<ObjectItf> }
unsafe impl Send for Global {}
unsafe impl Sync for Global {}

fn global() -> Option<&'static Global> {
    static G: OnceLock<Option<Global>> = OnceLock::new();
    G.get_or_init(|| unsafe {
        let mut obj: Itf<ObjectItf> = std::ptr::null();
        if slCreateEngine(&mut obj, 0, std::ptr::null(), 0, std::ptr::null(), std::ptr::null()) != OK { return None }
        if ((**obj).realize)(obj, FALSE) != OK { ((**obj).destroy)(obj); return None }
        let mut engine: Itf<EngineItf> = std::ptr::null();
        if ((**obj).get_interface)(obj, SL_IID_ENGINE, (&mut engine as *mut Itf<EngineItf>).cast()) != OK { ((**obj).destroy)(obj); return None }
        let mut mix: Itf<ObjectItf> = std::ptr::null();
        if ((**engine).create_output_mix)(engine, &mut mix, 0, std::ptr::null(), std::ptr::null()) != OK { return None }
        if ((**mix).realize)(mix, FALSE) != OK { ((**mix).destroy)(mix); return None }
        Some(Global { engine, mix })
    }).as_ref()
}

/// What the queue's callback works with.
struct State { feed: Arc<Mutex<Feed>>, clock: Clock, queue: Itf<QueueItf>, bufs: [Box<[i16]>; BUFFERS], next: usize, mix: Box<[f32]>, latency_ms: f64 }

impl State {
    /// Renders and queues the next buffer, `ahead` buffers already queued in front of it.
    unsafe fn refill(&mut self, ahead: usize) {
        let delay = (ahead * FRAMES) as f64 * 1000.0 / RATE as f64 + self.latency_ms;
        self.clock.fill(&mut self.feed.lock().unwrap(), &mut self.mix, delay);
        let buf = &mut self.bufs[self.next];
        for (o, s) in buf.iter_mut().zip(self.mix.iter()) { *o = (s.clamp(-1.0, 1.0) * 32767.0) as i16 }
        ((**self.queue).enqueue)(self.queue, buf.as_ptr().cast(), (buf.len() * 2) as u32);
        self.next = (self.next + 1) % BUFFERS;
    }
}

/// A buffer finished playing: the others are still queued ahead of its replacement.
unsafe extern "C" fn on_buffer(_: Itf<QueueItf>, ctx: *mut c_void) { (*ctx.cast::<State>()).refill(BUFFERS - 1) }

pub(super) struct Stream { player: Itf<ObjectItf>, play: Itf<PlayItf>, state: *mut State }

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            ((**self.play).set_play_state)(self.play, PLAYSTATE_STOPPED);
            // waits for a callback in progress, so the state can go after it
            ((**self.player).destroy)(self.player);
            drop(Box::from_raw(self.state));
        }
    }
}

unsafe fn open(feed: Arc<Mutex<Feed>>, t0: Instant, (lag, measure): (Arc<AtomicU64>, bool)) -> Option<Stream> {
    let g = global()?;
    let locator = QueueLocator { kind: DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE, buffers: BUFFERS as u32 };
    let format = PcmFormat { kind: DATAFORMAT_PCM, channels: 2, millihertz: RATE as u32 * 1000, bits: 16, container: 16, channel_mask: SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT, byte_order: BYTEORDER_LITTLEENDIAN };
    let mix = MixLocator { kind: DATALOCATOR_OUTPUTMIX, mix: g.mix };
    let (source, sink) = (DataPair { locator: (&locator as *const QueueLocator).cast(), format: (&format as *const PcmFormat).cast() }, DataPair { locator: (&mix as *const MixLocator).cast(), format: std::ptr::null() });
    let ids = [SL_IID_ANDROIDSIMPLEBUFFERQUEUE, SL_IID_ANDROIDCONFIGURATION];
    let required = [TRUE, FALSE];
    let mut player: Itf<ObjectItf> = std::ptr::null();
    if ((**g.engine).create_audio_player)(g.engine, &mut player, &source, &sink, 2, ids.as_ptr(), required.as_ptr()) != OK { return None }
    let fail = |player: Itf<ObjectItf>| { ((**player).destroy)(player); None };
    if ((**player).realize)(player, FALSE) != OK { return fail(player) }
    let (mut play, mut queue): (Itf<PlayItf>, Itf<QueueItf>) = (std::ptr::null(), std::ptr::null());
    if ((**player).get_interface)(player, SL_IID_PLAY, (&mut play as *mut Itf<PlayItf>).cast()) != OK { return fail(player) }
    if ((**player).get_interface)(player, SL_IID_ANDROIDSIMPLEBUFFERQUEUE, (&mut queue as *mut Itf<QueueItf>).cast()) != OK { return fail(player) }
    // the player's AudioTrack latency (ms), an Android extension: absent on some systems
    let mut latency_ms = FALLBACK_LATENCY_MS;
    let mut config: Itf<ConfigItf> = std::ptr::null();
    if ((**player).get_interface)(player, SL_IID_ANDROIDCONFIGURATION, (&mut config as *mut Itf<ConfigItf>).cast()) == OK {
        let (mut v, mut size) = (0u32, 4u32);
        if ((**config).get_configuration)(config, c"androidGetAudioLatency".as_ptr(), &mut size, (&mut v as *mut u32).cast()) == OK && v > 0 { latency_ms = v as f64 }
    }
    feed.lock().unwrap().set_format(RATE as u32, 2);
    let state = Box::into_raw(Box::new(State {
        feed, clock: Clock { t0, lag, measure, smooth: None, rate: RATE as f64, channels: 2 }, queue,
        bufs: std::array::from_fn(|_| vec![0i16; FRAMES * 2].into_boxed_slice()), next: 0, mix: vec![0f32; FRAMES * 2].into_boxed_slice(), latency_ms,
    }));
    if ((**queue).register_callback)(queue, on_buffer, state.cast()) != OK { fail(player); drop(Box::from_raw(state)); return None }
    // the queue starts full, then each finished buffer's callback queues the next
    for i in 0..BUFFERS { (*state).refill(i) }
    let stream = Stream { player, play, state };
    if ((**play).set_play_state)(play, PLAYSTATE_PLAYING) != OK { return None }
    Some(stream)
}
