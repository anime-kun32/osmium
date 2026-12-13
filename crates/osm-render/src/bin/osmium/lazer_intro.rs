//! osmium's own "Intro sequence" option: the files of osu!(lazer)'s Triangles intro, fetched once from ppy's osu-resources into
//! `Data/lazer` (in the background, when the option is on and they're missing; until they're in, the Circles intro plays).
use super::*;
use osm_render::intro_triangles::{FILES, SOURCE};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

pub(crate) fn dir(inst: &Path) -> PathBuf { inst.join("Data").join("lazer") }

/// The option asks for Triangles (never with `LEGACY`).
pub(crate) fn wanted(ctx: &Ctx) -> bool { osm_render::extras::enabled() && ctx.opts.borrow().cfg.str("IntroSequence") == Some("Triangles") }

/// Every file is in (the track unpacked into `triangles/`).
fn ready(dir: &Path) -> bool { current(dir) && FILES.iter().all(|f| dir.join(f).is_file()) && dir.join("triangles").join("audio.mp3").is_file() }

/// The folder's files are from the source in use now (its `source` file says so; written when a download starts).
fn current(dir: &Path) -> bool { std::fs::read_to_string(dir.join("source")).is_ok_and(|s| s == SOURCE) }

/// The Triangles intro for this start (files in, option on), else `None` (Circles).
pub(crate) fn load(ctx: &Ctx, voice: bool) -> Option<(osm_render::intro_triangles::Triangles, PathBuf)> {
    let d = dir(ctx.inst);
    if !wanted(ctx) || !ready(&d) { return None }
    let seed = rng().next_int() as u64;
    Some((osm_render::intro_triangles::Triangles::load(&d, seed, voice)?, d.join("triangles")))
}

/// This run's intro is Triangles (set by the menu once it plays): its voices replace stable's.
pub(crate) static ACTIVE: AtomicBool = AtomicBool::new(false);

/// lazer's "welcome" / "seeya" voice (`Samples/Intro`), while this run's intro is Triangles.
pub(crate) fn voice(inst: &Path, name: &str) -> Option<Arc<osm_audio::Sample>> {
    if !ACTIVE.load(Relaxed) { return None }
    osm_audio::decode_compressed(&std::fs::read(dir(inst).join("Samples/Intro").join(format!("{name}.mp3"))).ok()?).map(Arc::new)
}

/// When the game-wide flash started (ms on the game's clock, f64 bits; NaN: none).
static FLASH_AT: AtomicU64 = AtomicU64::new(f64::NAN.to_bits());
pub(crate) fn set_flash(at: f64) { FLASH_AT.store(at.to_bits(), Relaxed) }
/// The flash's alpha at `now`: drawn over every overlay, under the cursor.
pub(crate) fn flash(now: f64) -> f32 {
    let t = now - f64::from_bits(FLASH_AT.load(Relaxed));
    if t >= 0.0 { osm_render::intro_triangles::flash_alpha(t) } else { 0.0 }
}

/// All of `FILES` together, in bytes (the pinned commit's).
const TOTAL: u64 = 4_574_821;
/// Bytes in so far while the download runs, + 1 (0: not downloading).
static GOT: AtomicU64 = AtomicU64::new(0);

/// The running download's progress in percent, for the centre message.
pub(crate) fn progress() -> Option<u64> { GOT.load(Relaxed).checked_sub(1).map(|got| (got * 100 / TOTAL).min(100)) }

/// The download just finished with every file in (until `take_finished`).
static FINISHED: AtomicBool = AtomicBool::new(false);
/// True once, after the download finished: time for its notification.
pub(crate) fn take_finished() -> bool { FINISHED.swap(false, Relaxed) }

/// GET `url` into `path`, counting its bytes into `GOT` as they arrive.
fn fetch(url: &str, path: &Path) -> Option<()> {
    #[cfg(not(target_os = "wasi"))]
    let mut r = ureq::get(url).header("User-Agent", osm_render::direct::USER_AGENT).call().ok()?;
    #[cfg(not(target_os = "wasi"))]
    let mut body = r.body_mut().with_config().limit(64 << 20).reader();
    #[cfg(target_os = "wasi")]
    let mut body = osm_render::web::get(url).filter(|r| (200..300).contains(&r.status))?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    let tmp = path.with_extension("part");
    let mut f = std::fs::File::create(&tmp).ok()?;
    let mut buf = vec![0u8; 64 << 10];
    loop {
        let n = std::io::Read::read(&mut body, &mut buf).ok()?;
        if n == 0 { break }
        std::io::Write::write_all(&mut f, &buf[..n]).ok()?;
        GOT.fetch_add(n as u64, Relaxed);
    }
    drop(f);
    std::fs::rename(&tmp, path).ok()
}

/// Start fetching the files if the option wants them and they're missing (once per run).
pub(crate) fn fetch_if_wanted(ctx: &Ctx) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !wanted(ctx) || STARTED.load(Relaxed) { return }
    let d = dir(ctx.inst);
    if ready(&d) || STARTED.swap(true, Relaxed) { return }
    GOT.store(1, Relaxed);
    std::thread::spawn(move || {
        // files from another source (an older build's download): all of them go, this folder holds nothing else
        if !current(&d) {
            let _ = std::fs::remove_dir_all(&d);
            if std::fs::create_dir_all(&d).is_err() || std::fs::write(d.join("source"), SOURCE).is_err() { GOT.store(0, Relaxed); return }
        }
        for f in FILES {
            let path = d.join(f);
            // (one already in counts as done)
            if let Ok(m) = path.metadata() { GOT.fetch_add(m.len(), Relaxed); continue }
            if fetch(&osm_render::intro_triangles::url(f), &path).is_none() { eprintln!("Triangles intro: couldn't fetch {f}"); GOT.store(0, Relaxed); return }
        }
        let mut bad = vec![];
        match osm_assets::import::unzip(&d.join("Tracks/triangles.osz"), &d.join("triangles"), &mut bad) {
            Ok(()) => FINISHED.store(ready(&d), Relaxed),
            Err(e) => eprintln!("Triangles intro: {e}"),
        }
        GOT.store(0, Relaxed);
    });
}
