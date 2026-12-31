//! Android's output, through Oboe: AAudio from Android 8.1 (it skips 8.0's, which has known glitches), OpenSL ES before that, and in
//! compatibility mode. A stereo 16-bit stream at the device's own rate (its low-latency path), fed by a callback like a cpal one; the lag is
//! the latency Oboe measures (AAudio), else the stream's buffer plus an estimate of the system's own delay (OpenSL ES).

use super::{AtomicU64, Clock, Feed, COMPAT};
use oboe::{
    AudioApi, AudioOutputCallback, AudioOutputStreamSafe, AudioStream, AudioStreamBase,
    AudioStreamBuilder, DataCallbackResult, PerformanceMode, SharingMode, Stereo,
};
use std::sync::{atomic::Ordering, Arc, Mutex};
use std::time::Instant;

/// the system's delay past the stream's buffer when it can't be asked (`system_delay_ms`); the offset options correct the rest
const OPENSL_EXTRA_MS: f64 = 40.0;

/// OpenSL ES's delay past Oboe's own buffer, where Oboe can't measure it: the AudioTrack it plays into (sized at the minimum for the rate,
/// whose buffer is kept full) and the mixer and hardware after it (AudioManager's output latency, a hidden method that exists up to
/// Android 8, which is as far as OpenSL ES is used). This is what OpenSL ES's own "androidGetAudioLatency" reports, which Oboe doesn't pass on.
fn system_delay_ms(rate: i32) -> Option<f64> {
    use jni::{objects::JObject, JavaVM};
    let ctx = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let r = (|| -> jni::errors::Result<(i32, i32)> {
        // AudioTrack.getMinBufferSize(rate, CHANNEL_OUT_STEREO, ENCODING_PCM_16BIT): bytes, 4 a frame
        let min = env
            .call_static_method(
                "android/media/AudioTrack",
                "getMinBufferSize",
                "(III)I",
                &[rate.into(), 12.into(), 2.into()],
            )?
            .i()?;
        let context = unsafe { JObject::from_raw(ctx.context().cast()) };
        let name = env.new_string("audio")?;
        let am = env
            .call_method(
                &context,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&name).into()],
            )?
            .l()?;
        // STREAM_MUSIC
        let out = env
            .call_method(&am, "getOutputLatency", "(I)I", &[3.into()])?
            .i()?;
        Ok((min / 4, out))
    })();
    if r.is_err() {
        let _ = env.exception_clear();
    }
    let (frames, out) = r.ok().filter(|&(f, o)| f > 0 && o >= 0)?;
    Some(frames as f64 * 1000.0 / rate as f64 + out as f64)
}

struct Callback {
    feed: Arc<Mutex<Feed>>,
    clock: Clock,
    mix: Vec<f32>,
    /// `system_delay_ms` for an OpenSL ES stream (asked for at the first callback the stream can't measure itself)
    opensl: Option<f64>,
}

impl AudioOutputCallback for Callback {
    type FrameType = (i16, Stereo);

    fn on_audio_ready(
        &mut self,
        stream: &mut dyn AudioOutputStreamSafe,
        frames: &mut [(i16, i16)],
    ) -> DataCallbackResult {
        // the first frame of `frames` is heard `delay` ms from now
        let rate = stream.get_sample_rate() as f64;
        self.clock.rate = rate;
        let delay = stream.calculate_latency_millis().unwrap_or_else(|_| {
            let extra = *self.opensl.get_or_insert_with(|| {
                let ms = system_delay_ms(rate as i32);
                eprintln!(
                    "audio: OpenSL ES output, {} ms past Oboe's buffer",
                    ms.map_or(format!("~{OPENSL_EXTRA_MS} (estimated)"), |m| format!(
                        "{m:.1}"
                    ))
                );
                ms.unwrap_or(OPENSL_EXTRA_MS)
            });
            stream.get_buffer_size_in_frames() as f64 * 1000.0 / rate + extra
        });
        // (sized once: the callback asks for about the same number of frames every time)
        if self.mix.len() < frames.len() * 2 {
            self.mix.resize(frames.len() * 2, 0.0)
        }
        let mix = &mut self.mix[..frames.len() * 2];
        self.clock.fill(&mut self.feed.lock().unwrap(), mix, delay);
        // shortcut: 16-bit, so a mix past full scale clips here rather than after the system volume (stable's BASS hands it on as float);
        // the fast mixer path before Android 6 takes 16-bit only. Use f32 where the stream is AAudio if the headroom matters
        let s = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0) as i16;
        for (f, m) in frames.iter_mut().zip(mix.chunks_exact(2)) {
            *f = (s(m[0]), s(m[1]))
        }
        DataCallbackResult::Continue
    }
}

pub(super) fn open_stream(
    feed: Arc<Mutex<Feed>>,
    t0: Instant,
    (lag, measure): (Arc<AtomicU64>, bool),
) -> Option<Box<dyn std::any::Any>> {
    // before Android 8.1 (OpenSL ES) Oboe can't ask the system for the output's own rate and burst size; without them a stream is resampled
    // and kept off the low-latency (fast) mixer path: ~130 ms to the speaker instead of ~40 on a Galaxy Tab A (Android 5.1)
    static DEFAULTS: std::sync::Once = std::sync::Once::new();
    DEFAULTS.call_once(|| {
        if let Err(e) = oboe::DefaultStreamValues::init() {
            eprintln!("audio: no output defaults ({e})")
        }
        // OpenSL ES queues two bursts of ours ahead of the system's own buffering: a quarter of the system's burst each (240 frames on a
        // Galaxy Tab A, 5 ms) instead of a whole one cuts ~33 ms off the time to the speaker, which is what a hit sound waits (no
        // underruns there; AAudio sizes its own buffers and ignores this)
        let burst = oboe::DefaultStreamValues::get_frames_per_burst();
        if burst > 0 {
            oboe::DefaultStreamValues::set_frames_per_burst((burst / 4).max(96))
        }
    });
    let api = if COMPAT.load(Ordering::Relaxed) {
        AudioApi::OpenSLES
    } else {
        AudioApi::Unspecified
    };
    let cb = Callback {
        feed: feed.clone(),
        clock: Clock {
            t0,
            lag,
            measure,
            smooth: None,
            rate: 44100.0,
            channels: 2,
        },
        mix: vec![],
        opensl: None,
    };
    let mut stream = AudioStreamBuilder::default()
        .set_audio_api(api)
        .set_performance_mode(PerformanceMode::LowLatency)
        .set_sharing_mode(SharingMode::Shared)
        .set_i16()
        .set_stereo()
        .set_callback(cb)
        .open_stream()
        .map_err(|e| eprintln!("audio: {e}"))
        .ok()?;
    // (the callbacks start with the stream)
    feed.lock()
        .unwrap()
        .set_format(stream.get_sample_rate() as u32, 2);
    stream.start().map_err(|e| eprintln!("audio: {e}")).ok()?;
    Some(Box::new(stream))
}
