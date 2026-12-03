//! Android's output, through Oboe: AAudio from Android 8.1 (it skips 8.0's, which has known glitches), OpenSL ES before that, and in
//! compatibility mode. A stereo f32 stream at the device's own rate (its low-latency path), fed by a callback like a cpal one; the lag is
//! the latency Oboe measures (AAudio), else the stream's buffer plus an estimate of the system's own delay (OpenSL ES).

use super::{AtomicU64, Clock, Feed, COMPAT};
use oboe::{AudioApi, AudioOutputCallback, AudioOutputStreamSafe, AudioStream, AudioStreamBase, AudioStreamBuilder, DataCallbackResult, PerformanceMode, SharingMode, Stereo};
use std::sync::{atomic::Ordering, Arc, Mutex};
use std::time::Instant;

/// the system's delay past the stream's buffer where Oboe can't measure it (OpenSL ES; a typical figure for its mixer path); the offset
/// options correct the rest
// shortcut: an estimate; OpenSL ES's player reports its AudioTrack's latency ("androidGetAudioLatency"), which Oboe doesn't pass on
const OPENSL_EXTRA_MS: f64 = 40.0;

struct Callback { feed: Arc<Mutex<Feed>>, clock: Clock, mix: Vec<f32> }

impl AudioOutputCallback for Callback {
    type FrameType = (f32, Stereo);

    fn on_audio_ready(&mut self, stream: &mut dyn AudioOutputStreamSafe, frames: &mut [(f32, f32)]) -> DataCallbackResult {
        // the first frame of `frames` is heard `delay` ms from now
        let rate = stream.get_sample_rate() as f64;
        self.clock.rate = rate;
        let delay = stream.calculate_latency_millis().unwrap_or_else(|_| stream.get_buffer_size_in_frames() as f64 * 1000.0 / rate + OPENSL_EXTRA_MS);
        // (sized once: the callback asks for about the same number of frames every time)
        if self.mix.len() < frames.len() * 2 { self.mix.resize(frames.len() * 2, 0.0) }
        let mix = &mut self.mix[..frames.len() * 2];
        self.clock.fill(&mut self.feed.lock().unwrap(), mix, delay);
        for (f, m) in frames.iter_mut().zip(mix.chunks_exact(2)) { *f = (m[0], m[1]) }
        DataCallbackResult::Continue
    }
}

pub(super) fn open_stream(feed: Arc<Mutex<Feed>>, t0: Instant, (lag, measure): (Arc<AtomicU64>, bool)) -> Option<Box<dyn std::any::Any>> {
    let api = if COMPAT.load(Ordering::Relaxed) { AudioApi::OpenSLES } else { AudioApi::Unspecified };
    let cb = Callback { feed: feed.clone(), clock: Clock { t0, lag, measure, smooth: None, rate: 44100.0, channels: 2 }, mix: vec![] };
    let mut stream = AudioStreamBuilder::default().set_audio_api(api).set_performance_mode(PerformanceMode::LowLatency).set_sharing_mode(SharingMode::Shared)
        .set_f32().set_stereo().set_callback(cb).open_stream().map_err(|e| eprintln!("audio: {e}")).ok()?;
    // (the callbacks start with the stream)
    feed.lock().unwrap().set_format(stream.get_sample_rate() as u32, 2);
    stream.start().map_err(|e| eprintln!("audio: {e}")).ok()?;
    Some(Box::new(stream))
}
