//! osmium's own "Intro sequence" option: the files of osu!(lazer)'s Triangles intro, fetched once from ppy's osu-resources into
//! `Data/lazer` (in the background, when the option is on and they're missing; until they're in, the Circles intro plays).
use super::*;
use osm_render::intro_triangles::{FILES, SOURCE};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub(crate) fn dir(inst: &Path) -> PathBuf { inst.join("Data").join("lazer") }

/// The option asks for Triangles (never with `LEGACY`).
pub(crate) fn wanted(ctx: &Ctx) -> bool { osm_render::extras::enabled() && ctx.opts.borrow().cfg.str("IntroSequence") == Some("Triangles") }

/// Every file is in (the track unpacked into `triangles/`).
fn ready(dir: &Path) -> bool { FILES.iter().all(|f| dir.join(f).is_file()) && dir.join("triangles").join("audio.mp3").is_file() }

/// The Triangles intro for this start (files in, option on), else `None` (Circles).
pub(crate) fn load(ctx: &Ctx, voice: bool) -> Option<(osm_render::intro_triangles::Triangles, PathBuf)> {
    let d = dir(ctx.inst);
    if !wanted(ctx) || !ready(&d) { return None }
    let seed = rng().next_int() as u64;
    Some((osm_render::intro_triangles::Triangles::load(&d, seed, voice)?, d.join("triangles")))
}

/// Start fetching the files if the option wants them and they're missing (once per run).
pub(crate) fn fetch_if_wanted(ctx: &Ctx) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !wanted(ctx) || STARTED.load(Relaxed) { return }
    let d = dir(ctx.inst);
    if ready(&d) || STARTED.swap(true, Relaxed) { return }
    std::thread::spawn(move || {
        for f in FILES {
            let path = d.join(f);
            if path.is_file() { continue }
            let Some(body) = super::online_ui::http_get(&format!("{SOURCE}{f}")) else { eprintln!("Triangles intro: couldn't fetch {f}"); return };
            let tmp = path.with_extension("part");
            if path.parent().is_some_and(|p| std::fs::create_dir_all(p).is_err()) || std::fs::write(&tmp, body).is_err() || std::fs::rename(&tmp, &path).is_err() { return }
        }
        let mut bad = vec![];
        if let Err(e) = osm_assets::import::unzip(&d.join("Tracks/triangles.osz"), &d.join("triangles"), &mut bad) { eprintln!("Triangles intro: {e}") }
    });
}
