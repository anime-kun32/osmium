//! osmium's own "Intro sequence" option: the files of osu!(lazer)'s Triangles and Welcome intros, fetched once from ppy's
//! osu-resources into `Data/lazer` (in the background, when the option is on one of them and its files are missing; until they're in,
//! the Circles intro plays).
use super::*;
use osm_render::intro_triangles::SOURCE;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering::Relaxed};

pub(crate) fn dir(inst: &Path) -> PathBuf { inst.join("Data").join("lazer") }

/// One of lazer's intros.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind { Triangles = 1, Welcome = 2 }

impl Kind {
    fn from(v: u8) -> Option<Self> { match v { 1 => Some(Kind::Triangles), 2 => Some(Kind::Welcome), _ => None } }
    /// The option's value, and the name shown.
    pub(crate) fn name(self) -> &'static str { match self { Kind::Triangles => "Triangles", Kind::Welcome => "Welcome" } }
    fn files(self) -> &'static [&'static str] { match self { Kind::Triangles => osm_render::intro_triangles::FILES, Kind::Welcome => osm_render::intro_welcome::FILES } }
    /// All of its files together, in bytes (the pinned commits').
    fn total(self) -> u64 { match self { Kind::Triangles => 4_574_821, Kind::Welcome => 1_656_522 } }
    /// Its track: `Tracks/<this>.osz`, unpacked into the folder of this name.
    fn track(self) -> &'static str { match self { Kind::Triangles => "triangles", Kind::Welcome => "welcome" } }
    /// Where its voices are.
    fn samples(self) -> &'static str { match self { Kind::Triangles => "Samples/Intro", Kind::Welcome => "Samples/Intro/Welcome" } }
}

/// The option's value for Triangles with its own text: the same intro and files otherwise.
const RELOADED: &str = "Triangles Reloaded";

/// The intro the option asks for (never with `LEGACY`; `None`: Circles).
pub(crate) fn wanted(ctx: &Ctx) -> Option<Kind> {
    if !osm_render::extras::enabled() { return None }
    let o = ctx.opts.borrow();
    match o.cfg.str("IntroSequence")? {
        RELOADED => Some(Kind::Triangles),
        s => [Kind::Triangles, Kind::Welcome].into_iter().find(|k| s == k.name()),
    }
}

/// Every file is in (the track unpacked).
fn ready(dir: &Path, kind: Kind) -> bool {
    current(dir) && kind.files().iter().all(|f| dir.join(f).is_file())
        && std::fs::read_dir(dir.join(kind.track())).is_ok_and(|d| d.flatten().any(|e| e.path().extension().is_some_and(|x| x == "osu")))
}

/// The folder's files are from the source in use now (its `source` file says so; written when a download starts).
fn current(dir: &Path) -> bool { std::fs::read_to_string(dir.join("source")).is_ok_and(|s| s == SOURCE) }

/// Set up the option's intro on the menu for this start (its files in), returning its unpacked track's folder; else `None` (Circles).
/// `size`: the window's. `voice`: Triangles plays lazer's welcome voice itself (its track, which has one, won't play).
pub(crate) fn load(ctx: &Ctx, m: &mut menu::Menu, voice: bool, size: (usize, usize)) -> Option<(Kind, PathBuf)> {
    let (d, kind) = (dir(ctx.inst), wanted(ctx)?);
    if !ready(&d, kind) { return None }
    match kind {
        Kind::Triangles => {
            let o = ctx.opts.borrow();
            let mut tr = osm_render::intro_triangles::Triangles::load(&d, rng().next_int() as u64, voice, &o.l(osm_render::intro_triangles::TEXT_KEY))?;
            if o.cfg.str("IntroSequence") == Some(RELOADED) {
                tr.reloaded = osm_render::intro_triangles::Reloaded::new(ctx.builtin);
                let _ = SPLASH.set(Arc::new(osm_render::intro_triangles::splash(rng().next_int() as u64, size)));
            }
            m.triangles = Some(tr);
        }
        Kind::Welcome => {
            let mut w = osm_render::intro_welcome::Welcome::load(&d)?;
            // the skin's own text for supporters
            if osm_render::extras::supporter_skin() { if let Some(f) = ctx.skin().find_in("welcome_text", osm_assets::Source::Skin) { w.text = (Arc::new(f.img), f.scale as f32) } }
            m.welcome_intro = Some(w);
        }
    }
    Some((kind, d.join(kind.track())))
}

/// This run's intro (set by the menu once it plays; 0: stable's): its voices replace stable's.
static ACTIVE: AtomicU8 = AtomicU8::new(0);
pub(crate) fn set_active(kind: Kind) { ACTIVE.store(kind as u8, Relaxed) }

/// lazer's "welcome" / "seeya" voice (or Welcome's "welcome_piano"), while this run's intro is one of lazer's.
pub(crate) fn voice(inst: &Path, name: &str) -> Option<Arc<osm_audio::Sample>> {
    let kind = Kind::from(ACTIVE.load(Relaxed))?;
    // an add-on's (`triangles-welcome`, `triangles-seeya`)
    if let Some(s) = osm_assets::overridden(&format!("triangles-{name}")).filter(|_| kind == Kind::Triangles).and_then(osm_audio::decode) { return Some(Arc::new(s)) }
    osm_audio::decode_compressed(&std::fs::read(dir(inst).join(kind.samples()).join(format!("{name}.mp3"))).ok()?).map(Arc::new)
}

/// Triangles Reloaded's splash, before and under the flash (set once it's this run's intro).
static SPLASH: std::sync::OnceLock<Arc<osm_assets::Image>> = std::sync::OnceLock::new();

/// When the game-wide flash started (ms on the game's clock, f64 bits; NaN: none).
static FLASH_AT: AtomicU64 = AtomicU64::new(f64::NAN.to_bits());
pub(crate) fn set_flash(at: f64) { FLASH_AT.store(at.to_bits(), Relaxed) }
/// Draw Triangles' flash, or Triangles Reloaded's splash (its flash is the menu's own, behind the cookie), at `now`: over every overlay,
/// under the cursor.
pub(crate) fn draw_flash(cv: &mut osm_render::draw::Canvas, now: f64) {
    use osm_render::intro_triangles::{draw_splash, flash_alpha, FLASH_MS};
    let t = now - f64::from_bits(FLASH_AT.load(Relaxed));
    if !(0.0..FLASH_MS).contains(&t) { return }
    let cursor = cv.cursor.map(|c| cv.cmds.split_off(c));
    if let Some(s) = SPLASH.get() { draw_splash(cv, s, t) } else {
        cv.rect(0.0, 0.0, cv.w as f32, cv.h as f32, [255.0; 3], flash_alpha(t), true);
        // white at most, as in lazer: with HDR output the cookie would keep its pink, only brighter
        cv.sdr = true;
    }
    if let Some(c) = cursor { cv.cursor = Some(cv.cmds.len()); cv.cmds.extend(c) }
}

/// The intro being downloaded (0: none), and its bytes in so far.
static DOWNLOADING: AtomicU8 = AtomicU8::new(0);
static GOT: AtomicU64 = AtomicU64::new(0);

/// The running download's progress in percent, for the centre message.
pub(crate) fn progress() -> Option<u64> { Kind::from(DOWNLOADING.load(Relaxed)).map(|k| (GOT.load(Relaxed) * 100 / k.total()).min(100)) }

/// The intro whose download just finished with every file in (until `take_finished`).
static FINISHED: AtomicU8 = AtomicU8::new(0);
/// Once, after a download finished: the intro's name, for its notification.
pub(crate) fn take_finished() -> Option<&'static str> { Kind::from(FINISHED.swap(0, Relaxed)).map(Kind::name) }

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

/// Start fetching the option's intro if its files are missing (once per run each, one at a time).
pub(crate) fn fetch_if_wanted(ctx: &Ctx) {
    static STARTED: AtomicU8 = AtomicU8::new(0);
    let Some(kind) = wanted(ctx) else { return };
    if STARTED.load(Relaxed) & kind as u8 != 0 || DOWNLOADING.load(Relaxed) != 0 { return }
    let d = dir(ctx.inst);
    STARTED.fetch_or(kind as u8, Relaxed);
    if ready(&d, kind) { return }
    GOT.store(0, Relaxed);
    DOWNLOADING.store(kind as u8, Relaxed);
    std::thread::spawn(move || {
        let name = kind.name();
        (|| {
            // files from another source (an older build's download): all of them go, this folder holds nothing else
            if !current(&d) {
                let _ = std::fs::remove_dir_all(&d);
                if std::fs::create_dir_all(&d).is_err() || std::fs::write(d.join("source"), SOURCE).is_err() { return }
            }
            for f in kind.files() {
                let path = d.join(f);
                // (one already in counts as done)
                if let Ok(m) = path.metadata() { GOT.fetch_add(m.len(), Relaxed); continue }
                if fetch(&osm_render::intro_triangles::url(f), &path).is_none() { eprintln!("{name} intro: couldn't fetch {f}"); return }
            }
            let mut bad = vec![];
            match osm_assets::import::unzip(&d.join(format!("Tracks/{}.osz", kind.track())), &d.join(kind.track()), &mut bad) {
                Ok(()) => if ready(&d, kind) { FINISHED.store(kind as u8, Relaxed) },
                Err(e) => eprintln!("{name} intro: {e}"),
            }
        })();
        DOWNLOADING.store(0, Relaxed);
    });
}
