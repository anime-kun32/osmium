//! NXUI's game mode change sounds: osu!(lazer)'s, one per mode, with the music ducked under them as there. ppy's osu-resources
//! (CC BY-NC 4.0), fetched once into `Data/lazer-ui` in the background while NXUI is on; until they're in, the menu's own click plays.
use super::super::*;
use osm_audio::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::OnceLock;

const SOURCE: &str = "https://raw.githubusercontent.com/ppy/osu-resources/b86b30a9c1109f612fead25c269f8ad6cae4a1c1/osu.Game.Resources/Samples/UI/";
const FILES: [&str; 4] = [
    "ruleset-select-osu.wav",
    "ruleset-select-taiko.wav",
    "ruleset-select-fruits.wav",
    "ruleset-select-mania.wav",
];

fn dir(inst: &Path) -> PathBuf {
    inst.join("Data").join("lazer-ui")
}

/// Start fetching the missing files (once per run, with NXUI on).
pub(crate) fn fetch_if_wanted(ctx: &Ctx) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !osm_render::extras::nxui::on() || STARTED.swap(true, Relaxed) {
        return;
    }
    let d = dir(ctx.inst);
    std::thread::spawn(move || {
        for f in FILES {
            if !d.join(f).is_file()
                && super::lazer_intro::fetch(
                    &format!("{SOURCE}{f}"),
                    &d.join(f),
                    &AtomicU64::new(0),
                )
                .is_none()
            {
                eprintln!("couldn't fetch {f}")
            }
        }
    });
}

/// When the music was ducked (ms on the game's clock, f64 bits; NaN: never) and for how long before it comes back.
static DUCK: (AtomicU64, AtomicU64) = (AtomicU64::new(f64::NAN.to_bits()), AtomicU64::new(0));

/// Play mode `mode`'s sound, cutting the last one off, and duck the music. False: not with NXUI off or its file missing.
pub(crate) fn play(ctx: &Ctx, mode: i32) -> bool {
    static SAMPLES: [OnceLock<Arc<osm_audio::Sample>>; 4] = [const { OnceLock::new() }; 4];
    let m = mode.clamp(0, 3) as usize;
    if !osm_render::extras::nxui::on() {
        return false;
    }
    if SAMPLES[m].get().is_none() {
        let Some(s) = std::fs::read(dir(ctx.inst).join(FILES[m]))
            .ok()
            .and_then(|b| osm_audio::decode(&b))
        else {
            return false;
        };
        let _ = SAMPLES[m].set(Arc::new(s));
    }
    ctx.ui_sfx.stop_events();
    ctx.ui_sfx.events(vec![osm_audio::Hit {
        rate: 1.0,
        t: 0.0,
        s: SAMPLES[m].get().unwrap().clone(),
        vol: 1.0,
        pan: 0.0,
    }]);
    // (not when the sound can't be heard)
    if osm_audio::gain(osm_audio::EFFECT) > 0.0 {
        DUCK.0
            .store((ctx.t0.elapsed().as_secs_f64() * 1000.0).to_bits(), Relaxed);
        DUCK.1.store(if m == 3 { 750 } else { 500 }, Relaxed);
    }
    true
}

/// The music's level under the sound at `now`: a quarter at once, then back over 500 ms, easing in.
/// shortcut: lazer also muffles it (a 300 Hz low-pass), add when the mixer has a filter.
pub(crate) fn duck(now: f64) -> f64 {
    level(
        now - f64::from_bits(DUCK.0.load(Relaxed)),
        DUCK.1.load(Relaxed) as f64,
    )
}
fn level(t: f64, hold: f64) -> f64 {
    if t.is_nan() {
        1.0
    } else {
        0.25 + 0.75 * ((t - hold) / 500.0).clamp(0.0, 1.0).powi(2)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_music_comes_back() {
        use super::level;
        assert_eq!(
            [
                level(f64::NAN, 0.0),
                level(0.0, 500.0),
                level(500.0, 500.0),
                level(1000.0, 500.0),
                level(9e9, 750.0)
            ],
            [1.0, 0.25, 0.25, 1.0, 1.0]
        );
        assert!(level(750.0, 500.0) > 0.25 && level(750.0, 500.0) < 0.625);
    }
}
