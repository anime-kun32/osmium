//! The game binary's osmium!-only screens and tools (none of it runs with `LEGACY=1`): add-ons, video export, osu!(lazer)'s intros,
//! and how osmium's own options are read from the cfg.
pub mod addons;
pub mod export;
pub mod beatmap_source;
pub mod lazer_intro;
#[cfg(not(any(target_os = "wasi", target_os = "android", target_os = "cafe")))]
pub mod install_download;
use super::options;

/// osmium's hit object brightness (Options > Gameplay, 0-100 % on the screen's own brightness scale; 0 = off; LEGACY=1: off): the light
/// factor showing hit objects and the cursor as the screen would at that brightness, the rest staying at the brightness it has; 1 when off
/// or no screen brightness can be controlled. Asks the system (a few ms): once per play.
pub fn object_target(cfg: &options::Cfg) -> f32 {
    let p = if osm_render::extras::enabled() { cfg.num("HitObjectLevel", 0.0).clamp(0.0, 100.0) as f32 } else { 0.0 };
    if p <= 0.0 { return 1.0 }
    osm_render::extras::brightness::factor_to(p / 100.0).unwrap_or(1.0)
}

/// osmium's custom speeds (Options > Gameplay): the Double Time / Nightcore and Half Time rates, to the hundredth; stable's 1.5 / 0.75
/// with `LEGACY=1`.
pub fn user_rates(cfg: &options::Cfg) -> (f64, f64) {
    if !osm_render::extras::enabled() { return osm_beatmap::score::STABLE_RATES }
    let r = |k: &str, d: f64, lo: f64, hi: f64| (cfg.num(k, d).clamp(lo, hi) * 100.0).round() / 100.0;
    (r("RateDoubleTime", 1.5, 1.01, 2.0), r("RateHalfTime", 0.75, 0.5, 0.99))
}

/// osmium's HDR output option (Options > Graphics, default on; read at start: the window's buffers depend on it).
pub fn hdr_output(cfg: &options::Cfg) -> bool { osm_render::extras::enabled() && cfg.bool("HdrOutput", true) }

/// The Threading mode option: multi-threaded unless the cfg says SingleThread (stable mode, `LEGACY=1`: always single-threaded).
pub fn multi_threaded(cfg: &options::Cfg) -> bool { osm_render::extras::enabled() && cfg.str("ThreadingMode").unwrap_or("MultiThreaded") == "MultiThreaded" }
