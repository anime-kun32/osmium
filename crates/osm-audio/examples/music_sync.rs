//! dev aid: is the song clock what is heard? Plays a click track (a 5 ms 2 kHz burst every 500 ms of song time) through the engine while
//! capturing an input device (a sink's monitor, or a microphone near the speakers), then compares when each click arrived with the song
//! time the clock gave at that moment. usage: `music_sync [input name substring]` (none: lists the inputs; `default_sink` is the
//! default output's monitor). `OSM_AUDIO_BUF` as in the game. `BY_EXEC=1` times the capture by when its callback ran (the latest it can
//! have been captured) instead of PipeWire's capture timestamp, which proved unreliable.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
fn main() {
    let host = cpal::host_from_id(cpal::HostId::PipeWire).unwrap_or_else(|_| cpal::default_host());
    let Some(want) = std::env::args().nth(1) else {
        for d in host.input_devices().unwrap() {
            println!("{d}")
        }
        return;
    };
    let dev = host
        .input_devices()
        .unwrap()
        .find(|d| d.to_string().contains(&want))
        .expect("no such input");
    let cfg = dev.default_input_config().unwrap();
    let (rate, ch) = (cfg.sample_rate() as f64, cfg.channels() as usize);
    println!("input {dev}: {rate} Hz, {ch} ch, {:?}", cfg.sample_format());
    // the click track: 44.1 kHz stereo, clicks at song 1000, 1500, ... ms
    let n = 44100 * 12;
    let mut pcm = vec![0f32; n * 2];
    let clicks: Vec<f64> = (0..20).map(|k| 1000.0 + 500.0 * k as f64).collect();
    for &c in &clicks {
        let s = (c * 44.1) as usize;
        for i in 0..220 {
            let v = (i as f32 * 2000.0 * std::f32::consts::TAU / 44100.0).sin() * 0.9;
            pcm[(s + i) * 2] = v;
            pcm[(s + i) * 2 + 1] = v
        }
    }
    for v in &osm_audio::VOLUME {
        v.store(100, std::sync::atomic::Ordering::Relaxed)
    }
    let t0 = Instant::now();
    let ms = move || t0.elapsed().as_secs_f64() * 1000.0;
    // the monotonic clock (what PipeWire's timestamps are on) at t0, ms
    let mono0 = {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
        t.tv_sec as f64 * 1000.0 + t.tv_nsec as f64 / 1e6
    } - ms();
    // captured mono frames with the time of the first one, two ways: PipeWire's capture timestamp, and the latest it can have been
    // (the callback ran after the buffer's last frame was captured)
    let by_ts = std::env::var("BY_EXEC").map_or(true, |v| v.is_empty());
    let cap: Arc<Mutex<Vec<(f64, Vec<f32>)>>> = Default::default();
    let c2 = cap.clone();
    let stream = dev
        .build_input_stream(
            cfg.config(),
            move |d: &[f32], info: &cpal::InputCallbackInfo| {
                let n = d.len() / ch;
                let at = if by_ts {
                    info.timestamp()
                        .capture
                        .duration_since(cpal::StreamInstant::ZERO)
                        .as_secs_f64()
                        * 1000.0
                        - mono0
                } else {
                    ms() - n as f64 * 1000.0 / rate
                };
                c2.lock().unwrap().push((
                    at,
                    d.chunks(ch)
                        .map(|f| f.iter().sum::<f32>() / ch as f32)
                        .collect(),
                ));
            },
            |e| eprintln!("input: {e}"),
            None,
        )
        .unwrap();
    stream.play().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let engine = osm_audio::Engine::start(Some(Arc::new(osm_audio::Music::from_pcm(pcm))), 0.0);
    // (wall ms, song ms) samples of the clock
    let mut clock = vec![];
    while ms() < 11500.0 {
        clock.push((ms(), engine.song_time()));
        std::thread::sleep(Duration::from_micros(200))
    }
    drop(stream);
    println!("engine output lag {:.2} ms", engine.output_lag());
    let cap = cap.lock().unwrap();
    let peak = cap
        .iter()
        .flat_map(|c| c.1.iter())
        .fold(0f32, |m, v| m.max(v.abs()));
    println!("capture peak {peak:.4}");
    // each click found by a matched filter (the burst's 2 kHz, both phases) within ±80 ms of where the clock put it: the best-matching
    // start, then the song time the clock gave at that moment
    let (x, t): (Vec<f32>, Vec<f64>) = cap
        .iter()
        .flat_map(|(at, s)| {
            s.iter()
                .enumerate()
                .map(move |(i, &v)| (v, at + i as f64 * 1000.0 / rate))
        })
        .unzip();
    let len = (rate * 0.005) as usize;
    let song_at = |w: f64| {
        let k = clock
            .partition_point(|c: &(f64, f64)| c.0 <= w)
            .clamp(1, clock.len() - 1);
        let (a, b) = (clock[k - 1], clock[k]);
        a.1 + (b.1 - a.1) * (w - a.0) / (b.0 - a.0).max(1e-9)
    };
    let mut errs = vec![];
    for &c in &clicks {
        let Some(due) = clock.iter().find(|p| p.1 >= c).map(|p| p.0) else {
            continue;
        };
        let (from, to) = (
            t.partition_point(|&w| w < due - 80.0),
            t.partition_point(|&w| w < due + 80.0)
                .min(x.len().saturating_sub(len)),
        );
        let score = |i: usize| {
            let (mut a, mut b) = (0f64, 0f64);
            for k in 0..len {
                let ph = k as f64 * 2000.0 * std::f64::consts::TAU / rate;
                a += x[i + k] as f64 * ph.sin();
                b += x[i + k] as f64 * ph.cos()
            }
            a.hypot(b)
        };
        let scores: Vec<f64> = (from..to).map(score).collect();
        let Some((best, &m)) = scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) else {
            continue;
        };
        // and how clearly it stands out from the rest of the window (the median)
        let mut sorted = scores.clone();
        sorted.sort_by(f64::total_cmp);
        if m < 4.0 * sorted[sorted.len() / 2] {
            continue;
        }
        errs.push(song_at(t[from + best]) - c);
    }
    let mean = errs.iter().sum::<f64>() / errs.len().max(1) as f64;
    let (lo, hi) = errs
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), &e| (l.min(e), h.max(e)));
    println!("{} of {} clicks found; clock − heard: mean {mean:+.2} ms, range {lo:+.2} .. {hi:+.2} (positive: the clock is ahead of the sound)", errs.len(), clicks.len());
}
