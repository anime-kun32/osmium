//! usage: [OSU_PATH=<osu! install>] [OSMIUM_DATA=<data folder>] osmium [map.osu] [w h]      (needs `--features window`; no OSMIUM_DATA = the per-user data folder, see `default_dir`)
//!        osmium --frame|--skinned|--menu|--video ...   (headless frame / video dumps, see `view.rs`)
//! Without a map: title screen + menu; Play > Solo opens song select (↑↓ difficulty, ←→ set, Enter / click the selected panel plays, Esc back),
//! which comes back after each play. The first menu plays stable's intro ("welcome to osu!"); Exit plays the outro ("see ya", fade to black). With a map: straight into that map.
//! Fullscreen (borderless) when the cfg says `Fullscreen = 1` (default) and no [w h] is given; Alt+Enter (menu / song select) toggles. The window is resizable (frames are re-rendered at the new size). Z / X (the osu! click bindings, or the mouse buttons) hit, Esc leaves. OSM_MODS=<bitmask> sets the starting mods (song select's mod selection changes them),
//! OSM_AUDIO_LATENCY=<ms> the assumed output latency (default 100).
//! Linux: native Wayland when the session has it (pens through the tablet protocol); OSM_X11=1 uses X11 / XWayland.
//! Gameplay: input is polled every ~1 ms and judged live (`judge::Session`); a render thread records the draw list of the latest snapshot, the main thread submits it to the GPU (`osm_render::window`, GLES2); audio goes through `osm_audio::Engine`.
#![windows_subsystem = "windows"]
mod discord;
mod downloads;
mod export;
mod featured;
mod online;
mod scores;
mod seasonal;
mod view;

use osm_render::window::{Display, KeyCode as Key, MouseButton, Window};
use osm_assets::{Resources, SkinLookup};
use osm_beatmap::judge::{Input, Opts, Session};
use osm_render::bindings::{FRUITS_DASH, FRUITS_LEFT, FRUITS_RIGHT, TAIKO_INNER_LEFT, TAIKO_INNER_RIGHT, TAIKO_OUTER_LEFT, TAIKO_OUTER_RIGHT, TOGGLE_SCOREBOARD, MANIA_FASTER, MANIA_SLOWER, BOSS_KEY, DISABLE_MOUSE, FRAME_LIMITER, SCREENSHOT, OSM_LEFT, OSM_RIGHT, OSM_SMOKE, PAUSE, QUICK_RETRY, SKIP, VOLUME_DOWN, VOLUME_UP};
use osm_render::{menu, notification::{self, Notifications}, options::{self, Options}, volume::{self, Volume}, Scene};
use std::{cell::RefCell, path::{Path, PathBuf}, sync::{atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}, mpsc, Arc, Mutex}, time::{Duration, Instant}};

/// stable's `UseHighResolutionSprites`: the `@2x` art for windows at least 800 px high (or cfg HighResolution), never with cfg LowResolution
/// or a GPU limited to 2048 px textures
fn use_hires(height: usize, cfg: &options::Cfg, max_texture: i32) -> bool {
    (height >= 800 || cfg.bool("HighResolution", false)) && !cfg.bool("LowResolution", false) && max_texture > 2048
}

/// `vol`: the volume overlay, on the `t0` clock (shared by every screen so its timers survive screen changes)
/// `skin_dir`: the cfg's `Skin` folder (`None` = Default); `sample_dir`: the same when `SkinSamples` is on; both change with `reskin`
/// A leaderboard download's result: a reply (request token, body; None: failed) or an avatar.
enum LbGot { Scores(u64, Option<String>), Avatar(i32, Option<osm_assets::Image>) }

struct Ctx<'a> { inst: &'a Path, builtin: &'static [&'static Resources], sprites: RefCell<Arc<osm_render::skinned::Sprites>>, skin_dir: RefCell<Option<PathBuf>>, sample_dir: RefCell<Option<PathBuf>>,
    /// ModManager's mods: OSM_MODS at start, then the mod selection's
    mods: std::cell::Cell<i32>, vol: RefCell<Volume>, t0: Instant,
    /// centre message box (e.g. for the DisableMouseButtons toggle, F10)
    notice: RefCell<osm_render::notice::Notice>,
    /// FPS counter (cfg `FpsCounter`), fed once per presented frame; `mode`: the screen running (set by `volume`, for the counter's target rate)
    fps: RefCell<osm_render::fps::Fps>, mode: std::cell::Cell<volume::Mode>,
    /// the frame limiter (pacing every screen's frames to the counter's target rate); `paused`: the play is paused / on the fail menu
    /// (stable then runs at the menu rate)
    limiter: RefCell<Limiter>, paused: std::cell::Cell<bool>,
    /// one-shot UI sounds that must outlive the screen playing them (pause menu Retry / Back clicks: the play ends at the fade's end)
    ui_sfx: osm_audio::Engine,
    /// global tooltip, fed from the options panel's hovered row (the only tooltip source ported)
    tip: RefCell<osm_render::tooltip::Tooltip>,
    /// bottom-right notifications; `warned_mouse`: the DisableMouseButtons reminder was shown (once per run, like stable)
    notes: RefCell<Notifications>, warned_mouse: std::cell::Cell<bool>,
    /// the "interface is disabled" reminder was shown (once per run, like stable)
    warned_interface: std::cell::Cell<bool>,
    /// RawInput / MouseSpeed as of the last frame, for stable's change hooks (starts as (off, 1) so the load-time check runs once)
    raw_cfg: std::cell::Cell<(bool, f64)>,
    /// options panel; its `cfg` holds every setting (osu!.cfg + osu!.<user>.cfg)
    opts: RefCell<Options>,
    /// global dialogs (`GameBase.ShowDialog`): any screen queues one with `dialogs.borrow_mut().show(..)` and reads the clicked option's id
    /// from `dialog_pick` after `volume`; `dialog_buttons`: last frame's mouse buttons (click edges)
    dialogs: RefCell<osm_render::dialog::Dialogs>,
    /// Options > Input > Key Bindings (a dialog of its own: takes all input while open); osu!mania layout likewise
    keybinds: RefCell<osm_render::keybinds::KeyBindings>, mania_layout: RefCell<osm_render::mania_layout::ManiaLayout>,
    /// beatmap options' collections dialog (song select reads its events)
    collections: RefCell<osm_render::collections::CollectionDialog>,
    /// Options' account creation dialog, the replies to its requests ((dialog id, check only, username, email, password), reply),
    /// and osu!.db's player name at start-up (the account the "one account per person" warning names)
    account: RefCell<osm_render::account::AccountDialog>,
    account_replies: (mpsc::Sender<AccountReply>, mpsc::Receiver<AccountReply>), last_username: String,
    /// the skin's files changed on disk (skin.ini saved): reload it at the next `reskin`
    force_reskin: std::cell::Cell<bool>,
    /// cfg `Skin` as of the last `chosen_skin`
    skin_name: RefCell<String>,
    /// a skin being loaded by `reskin_bg`: its folder, the resolution it is loaded for, where the result arrives
    #[allow(clippy::type_complexity)]
    skin_load: RefCell<Option<(Option<PathBuf>, bool, mpsc::Receiver<(Option<osm_render::skinned::Sprites>, Box<dyn std::any::Any + Send>)>)>>,
    /// song select's mod selection (a dialog of its own, like the key bindings)
    mod_select: RefCell<osm_render::modselect::ModSelect>, dialog_pick: std::cell::Cell<Option<&'static str>>, dialog_buttons: std::cell::Cell<i32>,
    /// the panel took this frame's input (screens then ignore their keys too)
    opts_took: std::cell::Cell<bool>,
    /// cfg `Fullscreen` as last applied to the window (a command-line size stays independent: only a cfg *change* applies); `resizing`: the
    /// transition `present` runs to apply a change is in progress
    fullscreen: std::cell::Cell<bool>, resizing: std::cell::Cell<bool>,
    /// `use_hires` for the window's current height; `hires_applied`: the value the loaded sprites use (`reskin` reloads on a change, like
    /// stable's texture reload on a resize); `max_texture`: GL_MAX_TEXTURE_SIZE
    hires: std::cell::Cell<bool>, hires_applied: std::cell::Cell<bool>, max_texture: i32,
    /// in play: the Player's bloom update runs this frame (loaded, not paused, no fade-out), so it decides over a screen fade's pass
    player_bloom: std::cell::Cell<bool>,
    /// screen transition: black overlay level 0..140 (100 = opaque), state, ms of the last `present`
    fade: std::cell::Cell<(f64, Fade, f64)>,
    /// music level 10..100: dips while fading out, recovers after; the fade-out leaves gameplay
    music_k: std::cell::Cell<f64>, leaving_play: std::cell::Cell<bool>,
    /// the Exit transition runs over a screen other than the menu (`start_exit`)
    exiting: std::cell::Cell<bool>,
    /// wall ms the Exit transition started
    exit_at: std::cell::Cell<f64>,
    /// Boss key: the master volume to restore and whether the window has been away since; `boss_pause`: the play should pause
    boss: std::cell::Cell<Option<(i32, bool)>>, boss_pause: std::cell::Cell<bool>,
    /// osmium's test crash: when Ctrl + ` went down, and the countdown number last shown (0: none yet)
    crash_hold: std::cell::Cell<Option<(f64, i32)>>,
    /// the level only recovers while below this (100; the ranking screen: 50)
    music_cap: std::cell::Cell<f64>,
    /// last UI sound let through `ui_sound` (ms of `t0`)
    ui_last: std::cell::Cell<f64>, /// the window had focus at the last present (stable's `IsActive`)
    active: std::cell::Cell<bool>, /// menu / song-select sounds, decoded once (`Bank::preload`)
    bank: osm_audio::Bank<'a>,
    /// song select's beatmap list: scanned on a thread from startup (stable reads osu!.db at boot, not when song select opens), kept across plays
    sets: RefCell<Vec<Vec<osm_render::select::Diff>>>,
    /// song select's preview music when Play was chosen: it keeps playing into the Player, fading out while the map loads
    preview: RefCell<Option<osm_audio::Engine>>,
    /// stable's `Player.Playing`: inside the active play window (first object − preempt to last end + the 50 window), not in a break,
    /// not paused / failed / passed, not watching; set by `game` every frame
    playing: std::cell::Cell<bool>,
    /// song select after Play and its clock's origin, drawn under the player for its 1000 ms outro (`select::SongSelect::start_play`)
    outro: RefCell<Option<(osm_render::select::SongSelect, Instant)>>,
    /// a screen's bloom pass for this frame, drawn by `present` over everything (stable's runs after the whole frame)
    bloom: std::cell::Cell<Option<(f32, f32)>>,
    /// Visual Settings per beatmap folder (stable keeps them on the set's beatmap entries; shortcut: in memory, not written to osu!.db);
    /// the last play was left by the pause / fail menu's Retry (the drawer then opens without sliding); a tooltip from the play screen
    retry_from_play: std::cell::Cell<bool>,
    /// stable's per-map `DimLevel` (this session; folders): set by the dim slider when it differs from the global dim, and to the
    /// slider's value when a play with visual-settings changes ends
    dim_level: RefCell<std::collections::HashMap<PathBuf, i32>>,
    /// the last play's submitted mods gained TouchDevice (its ranking shows and keeps them); the last play was submitted (stable's
    /// `Score.Submit` ran: its ranking waits for the results); the last complete submission's map and answer
    touch_device: std::cell::Cell<bool>, submitting: std::cell::Cell<bool>,
    /// beatmap sets made online favourites this session (stable's `Beatmap.OnlineFavourite`)
    favourite_sets: RefCell<std::collections::HashSet<i32>>, submission: RefCell<Option<((String, u8), Option<String>)>>,
    /// stable's play and retry counters: plays this session, retries in a row (counted as a play screen ends, not while watching)
    play_count: std::cell::Cell<i32>, retry_count: std::cell::Cell<i32>, /// frames presented since the start (stable's TotalFramesRendered)
    frames: std::cell::Cell<u64>, /// stable's "replay to end" flag: a watched replay reached its last frame this session (or a failed play is watched from its menu); replays fail before their end only once it is set
    replay_to_end: std::cell::Cell<bool>, play_tip: RefCell<Option<String>>,
    scan: std::cell::Cell<Option<std::thread::JoinHandle<Vec<Vec<osm_render::select::Diff>>>>>,
    /// the Songs/ watcher; song select imports before it opens; leave song select to reopen it (F5, a drop)
    watch: osm_assets::import::Watch, import_pending: std::cell::Cell<bool>, reimport: std::cell::Cell<bool>,
    /// F5's full process; the changed folders to read again; bumped when the library
    /// changed (the menu reloads its track list and count); a dropped skin leaves gameplay / ranking for the menu
    full_import: std::cell::Cell<bool>, changed: RefCell<Vec<PathBuf>>,
    /// Songs/ folders whose changes the watcher ignores, until (game ms; stable turns its watcher off while a map updates)
    watch_mute: RefCell<Vec<(PathBuf, f64)>>,
    /// the last map an import added, selected when song select opens next
    // shortcut: only imports set it; stable also sets it for maps the startup scan finds that the database lacks, do that when the scan reports them
    last_added: RefCell<Option<PathBuf>>, library_gen: std::cell::Cell<u32>, /// `menu-background-N` index, 0 = not picked yet (stable keeps it for the session)
    menu_bg: std::cell::Cell<u32>, seasonal: RefCell<seasonal::Seasonal>, to_menu: std::cell::Cell<bool>,
    /// the running import (`start_import`)
    import_job: RefCell<Option<ImportJob>>,
    /// first-run beatmap downloads, decided on the first menu load (`featured::start`)
    featured: std::cell::OnceCell<()>,
    /// the bancho connection and its overlays (`poll_online`); `now_playing`: the play's (display title, MD5, beatmap id, mode) and the
    /// replay's player when watching, for the status sent to the server
    online: RefCell<OnlineUi>,
    /// Discord Rich Presence (`poll_discord`)
    discord: RefCell<discord::Discord>,
    /// the session's online leaderboards (lent to song select), their downloads' results
    leaderboards: RefCell<osm_render::leaderboard::Session>, lb_chan: (std::sync::mpsc::Sender<LbGot>, std::sync::mpsc::Receiver<LbGot>),
    /// maps (MD5, mode) whose leaderboard a score submission emptied since song select last looked
    submitted: RefCell<Vec<(String, u8)>>,
    /// the chat and the osu!Bancho users panel (F8 / F9); the user a profile dialog is about; the menu is idle
    chat: RefCell<osm_render::chat::Chat>, profile_user: std::cell::Cell<i32>, menu_idle: std::cell::Cell<bool>, last_input: std::cell::Cell<f64>,
    /// for the chat's bottom buttons in Play: (the intro skip window or the outro skip is on, the music is paused (the pause menu or
    /// Easy's recovery) and no resume click is awaited)
    chat_play: std::cell::Cell<(bool, bool)>,
    /// a leaderboard replay to watch next: its inputs, mods and seed
    /// the next watched replay as an .osr file's bytes (osmium's Export button renders it); video exports running: (process, video, temp .osr)
    watch_osr: RefCell<Option<Vec<u8>>>, renders: RefCell<Vec<(std::process::Child, PathBuf, PathBuf)>>,
    watch_replay: RefCell<Option<(Vec<Input>, i32, i32, String, i32, (i64, bool))>>, /// an opened .osr's ranking to show (its map, the
    /// score, the map's local + online offsets): song select opens it before anything else
    open_replay: RefCell<Option<(PathBuf, osm_db::Score, i32)>>, /// the watched replay's player (the next play's marquee and status)
    watch_player: RefCell<Option<String>>, /// the watched replay's score version (its mania scroll speeds)
    watch_version: std::cell::Cell<Option<i32>>,
    /// the watched replay's online score id and whether it came from the online rankings (its comments' target)
    watch_online: std::cell::Cell<(i64, bool)>, /// the game cursor's fade: (shown, since, alpha then)
    game_cursor: std::cell::Cell<(bool, f64, f32)>, /// input isn't handled (stable's `InputManager.HandleInput` off: the welcome sequence)
    no_input: std::cell::Cell<bool>, /// the background save's state
    bg_save: std::cell::Cell<BgSave>, now_playing: RefCell<Option<(String, String, i32, u8, Option<String>)>>,
    /// osu!direct downloads, the right-edge panel listing them, the download a cancel prompt is about; `in_direct`: osu!direct is up
    downloads: RefCell<downloads::Downloads>, dl_panel: RefCell<osm_render::downloads::Panel>, dl_abort: std::cell::Cell<Option<u64>>, in_direct: std::cell::Cell<bool>,
    /// osu!direct row downloads: their sets (for the start / finish messages), started / finished ones for the open screen, the map a
    /// re-download prompt is about, "Go to map" picked, the dialog's preview (set, engine, length)
    row_dls: RefCell<std::collections::HashSet<u32>>, dl_events: RefCell<Vec<(u32, Option<bool>)>>,
    /// imports from osu!(stable) / osu!(lazer): the copy threads' messages, finished sets for the open osu!direct, the beatmap dialog's Import picks
    /// the Import tab's rows in the osu!direct panel (ticked / importing sets) and clicks on them (unticks)
    import_rows: RefCell<Vec<osm_render::downloads::Item>>, import_unpicks: RefCell<Vec<u64>>,
    import_chan: (mpsc::Sender<CopyMsg>, mpsc::Receiver<CopyMsg>), import_events: RefCell<Vec<(osm_render::direct::Source, String, bool)>>, import_progress: RefCell<Vec<(osm_render::direct::Source, String, f64)>>, import_picks: RefCell<Vec<String>>, redownload: RefCell<Option<(osm_render::direct::OnlineMap, bool)>>,
    /// osu!direct's beatmap pickup (an opened replay's missing map) and the beatmap dialog's downloads, on whatever screen is up
    pickup: (mpsc::Sender<Pickup>, mpsc::Receiver<Pickup>), /// the set ids of the library song select holds while it runs (`ctx.sets` is lent to it)
    lent_set_ids: RefCell<Option<std::collections::HashSet<u32>>>,
    goto_set: std::cell::Cell<Option<u32>>, preview_audio: RefCell<Option<(u32, osm_audio::Engine, f64)>>,
    /// an import preview's song-select fades (`start_preview`): its level and start (`None`: osu!direct's, full volume as stable's), one
    /// fading out (engine, level), the next waiting for that fade (set, music, start, length), the last tick
    preview_fade: std::cell::Cell<Option<(f64, f64)>>, preview_out: RefCell<Option<(osm_audio::Engine, f64)>>,
    preview_next: RefCell<Option<(u32, Arc<osm_audio::Music>, f64, f64)>>, preview_t: std::cell::Cell<f64>,
    /// the screen's music is paused for that preview (`preview_hold`)
    preview_held: std::cell::Cell<bool>,
    /// cursor ripples (spawn ms of `t0`, window px); the drawn cursor history's clock last frame; set by the play loop each frame:
    /// (the Player's idle-cursor state, watching a replay / Auto)
    ripples: RefCell<Vec<(f64, (f32, f32))>>, ripple_clock: std::cell::Cell<Option<i32>>, ripple_play: std::cell::Cell<(bool, bool)>,
    /// this frame's balance for the UI sounds stable plays positionally (`ui_voice`)
    ui_pan: std::cell::Cell<f32>,
    /// the screen running (set before each `volume`); `reload`: stable's `ChangeMode(Unknown)`, the screen re-enters itself (menu, song
    /// select); `lib_op`: an Options > Maintenance action waiting for song select, which holds the library while it runs
    screen: std::cell::Cell<Screen>, reload: std::cell::Cell<bool>, lib_op: std::cell::Cell<Option<LibOp>>,
    /// md5s of maps the server refused as unsubmitted while song select held the library; it marks them
    unsubmitted: RefCell<Vec<String>>,
    /// beatmap folders and .osu files deleted this session, dropped from osu!.db at its next write (`save_db`)
    db_deleted: RefCell<Vec<PathBuf>>,
    /// Options > Skin > Preview: the map Auto plays next, from the screen running (`Player.StartAutoplay`), and stable's replay start time
    /// (the song ms that play starts at, taken by `game`)
    preview_play: RefCell<Option<PathBuf>>, replay_start: std::cell::Cell<i32>,
    /// where the map's music was when the play (true) or its ranking screen (false) closed: song select may continue from there
    play_exit: std::cell::Cell<Option<(f64, bool)>>,
    /// AutomaticCursorSizing's cursor factor for the play running (1 when off / not osu!)
    cursor_auto: std::cell::Cell<f32>,
    /// the screen setup applied to the window; Fullscreen / Letterboxing as last seen (stable's change hooks); the monitor's modes; a
    /// command-line size (then a plain window of it)
    display: std::cell::Cell<Option<Setup>>, screen_cfg: std::cell::Cell<(bool, bool)>, modes: Vec<(u32, u32)>, fixed_size: Option<(usize, usize)>,
    /// fullscreen left for the desktop while unfocused (alt-tab), put back on focus; the options panel was open last frame
    away: std::cell::Cell<bool>, opts_shown: std::cell::Cell<Option<bool>>,
    /// CompatibilityContext as last seen (a change restarts the game) and the restart pending
    compat: std::cell::Cell<bool>, threaded: std::cell::Cell<bool>, hdr: std::cell::Cell<bool>, restart: std::cell::Cell<bool>,
    /// the hit object brightness's light factor for the play running (1 outside one; `object_target`)
    object_k: std::cell::Cell<f32>,
    /// the next `game` watches the replay of the play just finished: it keeps that play's DT / HT rates
    keep_rates: std::cell::Cell<bool>,
    /// Options > Audio > Offset wizard was clicked (the menu / song select open it)
    offset_wizard: std::cell::Cell<bool>,
    /// DetectPerformanceIssues' background-app scan: on (shared with its thread) and what it found
    perf_scan: Arc<AtomicBool>, perf_found: Mutex<mpsc::Receiver<&'static str>> }

/// The screen setup (stable's `GameBase.SetScreenSize` / `ResizeGL` / `OsuGlControl.ResetViewport`): how the window shows the game, the game's
/// size, and its top-left in the window (letterboxing).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Setup { display: Display, game: (usize, usize), at: (i32, i32), letterbox: bool }

/// The largest video mode (`ResolutionHelper.FindNativeResolution`, from 640x480).
fn native_mode(modes: &[(u32, u32)]) -> (u32, u32) { modes.iter().fold((640, 480), |r, &m| if m.0 > r.0 || (m.0 == r.0 && m.1 > r.1) { m } else { r }) }

/// The setup the cfg asks for. Writes stable's corrections into the cfg: an unset size (9999) becomes the native resolution (fullscreen)
/// or the desktop's (windowed); letterboxing a game larger than the desktop turns letterboxing off; a fullscreen size the monitor has
/// no mode for falls back to the desktop's (true returned: stable's "resolution change failed" message). `fixed`: the command line's size.
fn screen_setup(cfg: &mut options::Cfg, desktop: (u32, u32), modes: &[(u32, u32)], fixed: Option<(usize, usize)>) -> (Setup, bool) {
    if let Some((w, h)) = fixed { return (Setup { display: Display::Windowed(w as u32, h as u32), game: (w, h), at: (0, 0), letterbox: false }, false) }
    let fs = cfg.bool("Fullscreen", true);
    let lb = cfg.bool("Letterboxing", fs);
    let (kw, kh) = if fs { ("WidthFullscreen", "HeightFullscreen") } else { ("Width", "Height") };
    let num = |cfg: &options::Cfg, k: &str| cfg.str(k).and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(9999);
    let (mut w, mut h) = (num(cfg, kw), num(cfg, kh));
    if w == 9999 || h == 9999 {
        (w, h) = if fs { native_mode(modes) } else { desktop };
        cfg.set(kw, w.to_string());
        cfg.set(kh, h.to_string());
    }
    if lb && (w > desktop.0 || h > desktop.1) { cfg.set("Letterboxing", "0".into()); return screen_setup(cfg, desktop, modes, fixed) }
    let mut failed = false;
    if fs && !lb && !modes.is_empty() && !modes.contains(&(w, h)) {
        (w, h) = desktop;
        cfg.set(kw, w.to_string());
        cfg.set(kh, h.to_string());
        failed = true;
    }
    // no taller than 0.8 of the width
    let h = h.min((w as f32 * 0.8) as u32);
    let client = if lb { desktop } else { (w, h) };
    // a window covering the desktop is borderless at its corner
    let display = if fs && !lb { Display::Exclusive(w, h) } else if client.0 >= desktop.0 && client.1 >= desktop.1 { Display::Borderless } else { Display::Windowed(client.0, client.1) };
    let at = if lb {
        let (px, py) = (cfg.num("LetterboxPositionX", 0.0).clamp(-100.0, 100.0).trunc() as f32, cfg.num("LetterboxPositionY", 0.0).clamp(-100.0, 100.0).trunc() as f32);
        (((desktop.0 as f32 - w as f32) / 2.0 * (100.0 + px) / 100.0) as i32, ((desktop.1 as f32 - h as f32) / 2.0 * (100.0 - py) / 100.0) as i32)
    } else { (0, 0) };
    (Setup { display, game: (w as usize, h as usize), at, letterbox: lb }, failed)
}

/// The settings this device can't use, greyed out in the options panel: HDR output where the window can't show it, and on Android,
/// the browser, the Wii U and macOS what their windows, input and audio can't do (one GL kind, no raw mouse, no confining the pointer,
/// always fullscreen, no device list).
fn unavailable_options(win: &Window) -> Vec<&'static str> {
    #[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
    let hdr = win.hdr_possible();
    #[cfg(any(target_os = "wasi", target_os = "cafe"))]
    let hdr = { let _ = win; false };
    let mut off = vec![];
    if !hdr { off.push("HdrOutput") }
    if cfg!(any(target_os = "android", target_os = "wasi", target_os = "cafe")) { off.extend(["CompatibilityContext", "RawInput", "AbsoluteToOsuWindow", "AudioDevice"]) }
    if cfg!(any(target_os = "android", target_os = "cafe", target_os = "macos")) { off.push("ConfineMouse") }
    if cfg!(any(target_os = "android", target_os = "cafe")) { off.extend(["Fullscreen", "MinimiseOnAltTabFullscreen", "Tablet"]) }
    off
}

/// Options > Graphics > resolution list (`Options.UpdateResolutions`): the monitor's modes, sorted, deduplicated, under 800x600 dropped
/// (stable's loop never checks the last one), plus a standard set when windowed or letterboxed; 4:3-or-narrower ones under a "standard"
/// header, wider under "widescreen". Fullscreen lists sizes up to the native height ("(native)" on it), windowed sizes up to the desktop
/// ("(borderless)" on the desktop's). The current size is picked; one not in the list is added as custom (an unset 9999: the last one).
fn resolution_options(modes: &[(u32, u32)], fs: bool, lb: bool, desktop: (u32, u32), current: (u32, u32), l: impl Fn(&str) -> String) -> (Vec<(String, String)>, String) {
    let tidy = |v: &mut Vec<(u32, u32)>| {
        v.sort();
        let mut i = 0;
        while i + 1 < v.len() { if v[i].0 < 800 || v[i].1 < 600 || v[i] == v[i + 1] { v.remove(i); } else { i += 1 } }
    };
    let mut res = modes.to_vec();
    if res.is_empty() { return (vec![], String::new()) }
    tidy(&mut res);
    let native = *res.last().unwrap();
    if !fs || lb {
        res.extend([(800, 600), (1024, 768), (1280, 960), (1600, 1200), (1920, 1440), (2560, 1920), (1024, 600), (1280, 800), (1366, 768), (1440, 900), (1680, 1050), (1920, 1080), (1920, 1200), (2560, 1440), (2560, 1600)]);
        tidy(&mut res);
    }
    let name = |r: (u32, u32)| format!("{}x{}", r.0, r.1);
    let mut out = vec![];
    for (wide, header) in [(false, "Options_Graphics_ResolutionStandard"), (true, "Options_Graphics_ResolutionWidescreen")] {
        let group: Vec<_> = res.iter().copied().filter(|r| (r.0 as f32 * 3.0 / (r.1 as f32 * 4.0) > 1.0) == wide).collect();
        if group.is_empty() { continue }
        out.push((l(header), options::DROP_HEADER.to_string()));
        for r in group {
            if fs {
                if r.1 <= native.1 { out.push((format!("{}{}", name(r), if r == native { format!(" {}", l("Options_Graphics_ResolutionNative")) } else { String::new() }), name(r))) }
            } else if r.0 <= desktop.0 && r.1 <= desktop.1 {
                out.push((format!("{}{}", name(r), if r == desktop { format!(" {}", l("Options_Graphics_ResolutionBorderless")) } else { String::new() }), name(r)));
            }
        }
    }
    let cur = name(current);
    if !out.iter().any(|o| o.1 == cur) {
        if current.0 == 9999 { return (out, name(*res.last().unwrap())) }
        out.push((format!("{cur} ({})", l("Options_Graphics_CustomResolution")), cur.clone()));
    }
    (out, cur)
}

/// Options > Maintenance actions on the whole library (`Ctx::lib`)
#[derive(Clone, Copy, PartialEq, Debug)]
enum LibOp { MarkPlayed, AskDeleteUnranked, DeleteUnranked, SkinPreview }

/// Track switches off the game thread. Stable opens the audio as a BASS stream (`BASS_StreamCreateFileUser`, decode on
/// demand), a few ms on the game thread; `menu::load_track` opens the song and reads its header, so it runs here. The newest
/// request wins (older results are dropped, like stable's background loads).
struct Loader { tx: mpsc::Sender<(u64, Option<menu::Track>)>, rx: mpsc::Receiver<(u64, Option<menu::Track>)>, gen: u64,
    /// the track being loaded, and whether it starts at its preview point (song select) or from 0 (title screen)
    want: Option<PathBuf>, preview: bool,
    /// back from a play: the music's position then, and whether straight from the Player (`Ctx::play_exit`)
    resume: Option<(f64, bool)> }

impl Loader {
    fn new() -> Self { let (tx, rx) = mpsc::channel(); Self { tx, rx, gen: 0, want: None, preview: false, resume: None } }
    fn request(&mut self, p: &Path, preview: bool) {
        self.gen += 1;
        (self.want, self.preview, self.resume) = (Some(p.to_path_buf()), preview, None);
        let (tx, g, p) = (self.tx.clone(), self.gen, p.to_path_buf());
        std::thread::spawn(move || { let _ = tx.send((g, menu::load_track(&p))); });
    }
    /// The requested track once loaded (`None` inside: it failed), with the song time to start it at and whether that continues
    /// the play's music.
    fn poll(&mut self) -> Option<(Option<menu::Track>, f64, bool)> {
        let mut got = None;
        while let Ok((g, t)) = self.rx.try_recv() { if g == self.gen { got = Some(t) } }
        let t = got?;
        self.want = None;
        // stable's song select after a play: straight from the Player only between 10 s in and 10 s before the end, and (either
        // way) before 98 % of the track; otherwise the preview point
        let len = t.as_ref().map_or(0.0, |t| t.music.len_ms());
        let resume = self.resume.take().filter(|&(at, from_play)| (!from_play || at > 10000.0 && at < len - 10000.0) && at / len < 0.98).map(|r| r.0);
        let at = resume.unwrap_or(if self.preview { t.as_ref().map_or(0.0, |t| t.preview_ms) } else { 0.0 });
        Some((t, at, resume.is_some()))
    }
}

impl Ctx<'_> {
    /// stable's UI sound call drops a sample within 50 ms of the previous one (one timestamp shared by all
    /// of them), so hovering rows while scrolling does not burst. Callers pass only samples stable sends through it.
    /// A screen's sound name and its balance: stable plays most UI sounds positionally (balance (cursor x / width − 0.5) · 0.4, in play
    /// the playfield cursor's x / 512); a leading '!' marks one it plays centred (buttons' clicks, checkboxes, the carousel, ...).
    fn ui_voice<'a>(&self, n: &'a str) -> (&'a str, f32) { match n.strip_prefix('!') { Some(b) => (b, 0.0), None => (n, self.ui_pan.get()) } }

    fn ui_sound(&self) -> bool {
        // nothing while the window is inactive (and the throttle clock isn't touched)
        if !self.active.get() { return false }
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        if now - self.ui_last.get() <= 50.0 { return false }
        self.ui_last.set(now);
        true
    }
    /// A new screen starts (from every screen's init): after a fade-out the overlay restarts at 140, so the screen stays black
    /// for 40 levels before fading in.
    fn fade_in(&self) {
        let (v, st, t) = self.fade.get();
        self.fade.set((if st != Fade::Idle { 140.0 } else { v }, Fade::In, t));
    }
    /// Leaving the screen: the overlay rises from where it is; the caller keeps running the old screen until `faded`.
    /// Also stable's screen change: the centre message is cleared.
    fn fade_out(&self, from_play: bool) {
        let (v, _, t) = self.fade.get();
        self.fade.set((v, Fade::Out, t));
        self.leaving_play.set(from_play);
        self.notice.borrow_mut().clear(self.t0.elapsed().as_secs_f64() * 1000.0);
    }
    /// The screen darkens to `level` (percent) at once and fades back in (the intro skip's flash).
    fn flash(&self, level: f64) { let (_, _, t) = self.fade.get(); self.fade.set((level, Fade::In, t)) }
    /// The Exit transition over the current screen: the overlay rises 0.6 per 60 fps frame, music volume
    /// (1 − v)³, window opacity min(1, 3 − 3v) (in `present`); the caller plays "seeya" and quits once `faded`.
    /// A screen-setup fade in progress is dropped: its fade back in would cancel the Exit.
    fn start_exit(&self) { self.exiting.set(true); self.resizing.set(false); self.mark_exit(); self.fade_out(false) }
    /// The Exit sequence began (also the menu's own outro): `present` shows the OS pointer and drops raw input from here on.
    fn mark_exit(&self) { if self.exit_at.get().is_nan() { self.exit_at.set(self.t0.elapsed().as_secs_f64() * 1000.0) } }
    /// The exit prompt (cfg ConfirmExit, or downloads running); "exit" comes back through `dialog_pick`. The text is hard-coded English in stable.
    fn exit_prompt(&self) {
        use osm_render::dialog::*;
        let o = self.opts.borrow();
        let text = if self.downloading() { "Exiting will cancel all active downloads!\nAre you sure you want to exit osu!?" } else { "Are you sure you want to exit osu!?" };
        self.dialogs.borrow_mut().show(Dialog::new(text).opt(o.l("General_Confirm"), YELLOW_GREEN, Some("exit")).opt(o.l("General_Cancel"), ORANGE_RED, None));
    }
    /// osu!direct downloads queued or running: exiting asks first, whatever ConfirmExit says
    fn downloading(&self) -> bool { self.downloads.borrow().active() }
    /// The music engine's volume for the transition level (call every frame; the level only moves in `present`).
    fn music_level(&self, e: Option<&osm_audio::Engine>) { if let Some(e) = e { e.music_volume((self.music_k.get() / 100.0) as f32) } }
    /// While the beatmap dialog's preview plays the screen's music is paused (every frame, so a newly started track is too); it goes on
    /// when the preview ends or its dialog closes. Menu and song select (osu!direct has its music paused already).
    fn preview_hold(&self, e: Option<&osm_audio::Engine>) {
        let previewing = self.preview_audio.borrow().is_some() || self.preview_out.borrow().is_some() || self.preview_next.borrow().is_some();
        if let Some(e) = e { if previewing { e.pause(true) } else if self.preview_held.get() { e.pause(false) } }
        self.preview_held.set(previewing);
    }
    /// Stop the beatmap dialog's preview: an import preview fades out like song select's (`SongSelection.UpdateMusic`: the level −8 per
    /// update, 0.96 / ms, to 10, then it stops); osu!direct's stops at once (stable's `ResetAudioPreview`).
    /// Whether a set is in the library (song select's copy while it holds the library).
    fn have_set(&self, set: u32) -> bool {
        match self.sets.try_borrow() { Ok(s) => s.iter().flatten().any(|d| d.ids[1] as u32 == set), Err(_) => self.lent_set_ids.borrow().as_ref().is_some_and(|l| l.contains(&set)) }
    }

    /// stable's `ShowResponseDialog` for an online map: the beatmap dialog, its large thumbnail and its preview (from the start).
    fn respond_online(&self, now: f64, m: osm_render::direct::OnlineMap) {
        let set = m.set_id;
        self.stop_preview();
        self.dl_panel.borrow_mut().respond(now, m, self.have_set(set), self.row_dls.borrow().contains(&set));
        let tx = self.pickup.0.clone();
        std::thread::spawn(move || { let _ = tx.send(Pickup::BigThumb(set, http_get(&format!("{}/thumb/{set}l.jpg", osm_render::bancho::web("b"))).and_then(|b| osm_assets::decode_jpeg(&b)))); });
        let tx = self.pickup.0.clone();
        std::thread::spawn(move || {
            let path = http_get(&format!("{}/preview/{set}.mp3", osm_render::bancho::web("b"))).and_then(|b| { let p = osm_assets::temp_dir().join(format!("osmium-preview-{set}.mp3")); std::fs::write(&p, b).ok().map(|_| p) });
            let _ = tx.send(Pickup::Preview(set, path));
        });
    }

    /// stable's `OsuDirect.HandlePickup(checksum)`: a supporter's server is asked for the map (`osu-search-set.php`, "Looking up
    /// beatmap..."), and what it finds opens the beatmap dialog; nothing found, or not a supporter: "ScoreManager_DontHaveBeatmap".
    fn pickup_lookup(&self, md5: &str, now: f64, h: f32) {
        let supporter = osm_render::bancho::ME.read().ok().is_some_and(|m| m.as_ref().is_some_and(|m| m.privileges & 4 != 0));
        if !supporter { let s = self.opts.borrow().l("ScoreManager_DontHaveBeatmap"); self.notes.borrow_mut().show_default(&s, now, h); return }
        // (an empty checksum is never looked up, and nothing is said)
        if md5.is_empty() { return }
        self.notice.borrow_mut().show("Looking up beatmap...", 1000.0, now, h);
        let url = { let o = self.opts.borrow(); format!("{}/web/osu-search-set.php?u={}&h={}&c={md5}", osm_render::bancho::web("osu"), osm_render::leaderboard::url_encode(o.cfg.str("Username").unwrap_or("")), o.password.clone().unwrap_or_default()) };
        let tx = self.pickup.0.clone();
        std::thread::spawn(move || {
            let body = osu_get(&url).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
            // an answer that doesn't parse throws in stable's callback: neither the dialog nor the notice
            let found = if body.is_empty() { Some(None) } else { osm_render::direct::OnlineMap::parse(&body).map(Some) };
            if let Some(f) = found { let _ = tx.send(Pickup::Found(f)); }
        });
    }

    /// This frame's pickup messages (every screen, from `volume`).
    fn pickups(&self, win: &Window, now: f64) {
        let h = win.get_size().1 as f32;
        for p in self.pickup.1.try_iter().collect::<Vec<_>>() {
            match p {
                Pickup::Found(Some(m)) => self.respond_online(now, m),
                Pickup::Found(None) => { let s = self.opts.borrow().l("ScoreManager_DontHaveBeatmap"); self.notes.borrow_mut().show_default(&s, now, h) }
                Pickup::BigThumb(set, img) => { let pv = self.preview_audio.borrow().as_ref().is_some_and(|p| p.0 == set); self.dl_panel.borrow_mut().response_thumb(now, set, img, pv) }
                // the preview plays while its dialog is still up
                Pickup::Preview(set, Some(path)) => if self.dl_panel.borrow().responding() == Some(set) {
                    if let Some(m) = osm_audio::Music::open(&path) { let len = m.len_ms(); self.start_preview(set, m, 0.0, len, false); self.dl_panel.borrow_mut().preview_started(now, set) }
                },
                Pickup::Preview(_, None) => {}
            }
        }
    }

    fn stop_preview(&self) {
        let Some((_, mut e, _)) = self.preview_audio.borrow_mut().take() else { return };
        match self.preview_fade.take() {
            Some((k, _)) => if let Some((mut o, _)) = self.preview_out.borrow_mut().replace((e, k)) { o.stop() },
            None => e.stop(),
        }
    }

    /// Start a dialog preview of `m` at `start` ms. `fade` (an import's: the map's own audio, like song select's preview): after a
    /// preview still fading out, from silence, held at 0 until the audio reaches `start`, then +2 per 60 fps tick (0.12 / ms) to 100;
    /// osu!direct's play at once at full volume (stable's).
    fn start_preview(&self, set: u32, m: Arc<osm_audio::Music>, start: f64, len: f64, fade: bool) {
        self.stop_preview();
        *self.preview_next.borrow_mut() = None;
        if fade && self.preview_out.borrow().is_some() { *self.preview_next.borrow_mut() = Some((set, m, start, len)); return }
        let e = osm_audio::Engine::start(Some(m), start);
        if fade { e.music_volume(0.0) }
        *self.preview_audio.borrow_mut() = Some((set, e, len));
        self.preview_fade.set(fade.then_some((0.0, start)));
    }

    /// Every frame: the import previews' fades.
    fn preview_tick(&self) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let dt = if self.preview_t.get().is_nan() { 0.0 } else { (now - self.preview_t.get()).clamp(0.0, 100.0) };
        self.preview_t.set(now);
        if let (Some((k, start)), Some(p)) = (self.preview_fade.get(), self.preview_audio.borrow().as_ref()) {
            let k = if p.1.song_time() < start { 0.0 } else { (k + 0.12 * dt).min(100.0) };
            p.1.music_volume((k / 100.0) as f32);
            self.preview_fade.set(Some((k, start)));
        }
        let faded = self.preview_out.borrow_mut().as_mut().is_some_and(|(e, k)| { *k -= 0.96 * dt; e.music_volume((k.max(0.0) / 100.0) as f32); *k <= 10.0 });
        if faded {
            if let Some((mut e, _)) = self.preview_out.borrow_mut().take() { e.stop() }
            // (taken out first: `start_preview` borrows `preview_next` again)
            let next = self.preview_next.borrow_mut().take();
            if let Some((set, m, start, len)) = next { self.start_preview(set, m, start, len, true) }
        }
    }

    /// Alt+Enter (Menu / SelectPlay only) toggles cfg `Fullscreen`; `present` applies it. True: the Enter was taken.
    fn alt_enter(&self, win: &Window) -> bool {
        let alt = win.is_key_down(Key::AltLeft) || win.is_key_down(Key::AltRight);
        if !alt || !(win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter)) { return false }
        let mut o = self.opts.borrow_mut();
        let fs = !o.cfg.bool("Fullscreen", true);
        o.cfg.set("Fullscreen", if fs { "1" } else { "0" }.into());
        true
    }
    fn faded(&self) -> bool { self.fade.get().1 == Fade::Done }
    fn fading_out(&self) -> bool { matches!(self.fade.get().1, Fade::Out | Fade::Done) }

    fn skin(&self) -> SkinLookup<'_> { SkinLookup { beatmap_dir: None, skin_dir: self.skin_dir.borrow().clone(), builtin: self.builtin, hires: self.hires_applied.get() } }
    fn sprites(&self) -> Arc<osm_render::skinned::Sprites> { self.sprites.borrow().clone() }

    /// The cfg's skin folder and `SkinSamples`. A newly chosen skin is looked up on disk afresh, like stable's skin load: folders and
    /// files added or changed while the game runs are seen.
    fn chosen_skin(&self) -> (Option<PathBuf>, bool) {
        let o = self.opts.borrow();
        let name = o.cfg.str("Skin").unwrap_or_default();
        if *self.skin_name.borrow() != name { osm_assets::forget_listings(); *self.skin_name.borrow_mut() = name.to_owned() }
        (skin_dir(self.inst, &o.cfg), o.cfg.bool("SkinSamples", true))
    }

    /// Options > Skin / "Use skin's sound samples" changed (reloads the skin in place): reload the gameplay sprites, the
    /// cursor and the UI sounds. True when the skin itself changed, so the screen reloads its own sprites too.
    /// `reskin` without the stall: the skin's sprites, and the screen's own through `screen`, load on another thread; the answer comes
    /// some frames later (Some: the skin changed, with what `screen` made). The game keeps drawing the old skin meanwhile.
    fn reskin_bg<T: Send + 'static>(&self, screen: impl FnOnce(&SkinLookup) -> T + Send + 'static) -> Option<T> {
        let (dir, samples) = self.chosen_skin();
        let sample_dir = dir.clone().filter(|_| samples);
        if *self.sample_dir.borrow() != sample_dir { self.bank.set_skin_dir(sample_dir.as_deref()); self.bank.preload(UI_SOUNDS); *self.sample_dir.borrow_mut() = sample_dir }
        let hires = self.hires.get();
        let mut slot = self.skin_load.borrow_mut();
        if let Some((d, h, rx)) = slot.as_ref() {
            if (d, *h) == (&dir, hires) {
                let Ok((sprites, made)) = rx.try_recv() else { return None };
                *slot = None;
                *self.skin_dir.borrow_mut() = dir;
                self.hires_applied.set(hires);
                if let Some(sp) = sprites { *self.sprites.borrow_mut() = Arc::new(sp) }
                self.reskin_overlays();
                // made for another screen (it changed meanwhile): this screen's, now
                return Some(match made.downcast::<T>() { Ok(t) => *t, Err(_) => screen(&self.skin()) });
            }
            // the choice changed again: that load is dropped
            *slot = None;
        }
        if *self.skin_dir.borrow() == dir && self.hires_applied.get() == hires && !self.force_reskin.replace(false) { return None }
        let (tx, rx) = mpsc::channel();
        let skin = SkinLookup { beatmap_dir: None, skin_dir: dir.clone(), builtin: self.builtin, hires };
        std::thread::spawn(move || { let made: Box<dyn std::any::Any + Send> = Box::new(screen(&skin)); let _ = tx.send((osm_render::skinned::Sprites::load(&skin), made)); });
        *slot = Some((dir, hires, rx));
        None
    }

    /// The session-long overlays take the new skin's sprites too, keeping their state. (Key bindings, mania layout, downloads, FPS
    /// and the online overlay only use built-in art.)
    fn reskin_overlays(&self) {
        let skin = self.skin();
        self.opts.borrow_mut().reskin(&skin);
        self.vol.borrow_mut().reskin(&skin);
        self.notes.borrow_mut().reskin(&skin);
        self.dialogs.borrow_mut().reskin(&skin);
        self.collections.borrow_mut().reskin(&skin);
        self.account.borrow_mut().reskin(&skin);
        self.mod_select.borrow_mut().reskin(&skin);
        self.chat.borrow_mut().reskin(&skin);
    }

    fn reskin(&self) -> bool {
        let (dir, samples) = self.chosen_skin();
        let sample_dir = dir.clone().filter(|_| samples);
        if *self.sample_dir.borrow() != sample_dir { self.bank.set_skin_dir(sample_dir.as_deref()); self.bank.preload(UI_SOUNDS); *self.sample_dir.borrow_mut() = sample_dir }
        if *self.skin_dir.borrow() == dir && self.hires_applied.get() == self.hires.get() && !self.force_reskin.replace(false) { return false }
        *self.skin_dir.borrow_mut() = dir;
        self.hires_applied.set(self.hires.get());
        if let Some(sp) = osm_render::skinned::Sprites::load(&self.skin()) { *self.sprites.borrow_mut() = Arc::new(sp) }
        self.reskin_overlays();
        true
    }

    /// Feed this frame's input to the open dialog (`InputTargetPriority.Dialog`: it takes everything while open), the options panel
    /// (`InputTargetPriority.Options`), then the volume overlay; plays their sounds on `sfx` and returns what they took. A clicked dialog
    /// option lands in `dialog_pick`.
    fn volume(&self, win: &Window, mode: volume::Mode, sfx: &osm_audio::Engine, bank: &osm_audio::Bank) -> volume::Taken {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        self.mode.set(mode);
        self.pickups(win, now);
        // a press held on something clickable keeps every scroll area off the wheel (stable's handled click)
        let mbits = |f: &dyn Fn(MouseButton) -> bool| [MouseButton::Left, MouseButton::Right, MouseButton::Middle].iter().enumerate().fold(0u8, |m, (k, &b)| m | (f(b) as u8) << k);
        osm_render::click::frame(mbits(&|b| win.get_mouse_down(b)), mbits(&|b| win.is_mouse_pressed(b)));
        // the Exit sequence turns input handling off: nothing is hovered or clicked (the window drops the buttons and keys; the
        // cursor still moves, for the menu's parallax)
        let exiting = !self.exit_at.get().is_nan();
        // notifications: queued while actually playing (`playing`) with PopupDuringGameplay off (the shown ones fade out then), or
        // while input handling is off (the welcome sequence, exiting); set before this frame's online events can show one
        let quiet = mode == volume::Mode::Play && self.playing.get() && !self.opts.borrow().cfg.bool("PopupDuringGameplay", true);
        let blocked = quiet || self.no_input.get() || exiting;
        self.notes.borrow_mut().set_blocked(blocked);
        let mouse = if exiting { (-1e4, -1e4) } else { win.get_mouse_pos() };
        {
            let (mx, my) = win.get_mouse_pos();
            let (w, h) = win.get_size();
            // shortcut: in play stable reads the ruleset's mouse position, which may be the replay cursor while watching; this is the real mouse
            let x = if mode == volume::Mode::Play { Scene::screen_to_field(mx, my, w, h).0 / 512.0 } else { mx / w.max(1) as f32 };
            self.ui_pan.set((x - 0.5) * 0.4);
        }
        let pitched = |n: &str, p: f32| { let (n, pan) = self.ui_voice(n); if let Some(s) = bank.named(n) { sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s: Arc::new(s.pitched(p)), vol: 1.0, pan }]) } };
        let mut dlg = self.dialogs.borrow_mut();
        let was_open = dlg.active();
        let buttons = win.mouse_buttons();
        let prev = self.dialog_buttons.replace(buttons);
        let (press, release) = (buttons & !prev & 3 != 0, prev & !buttons & 3 != 0);
        let mut dkeys = vec![];
        for (k, c) in [(Key::Enter, '\n'), (Key::NumpadEnter, '\n'), (Key::Escape, '\x1b'), (Key::Digit1, '1'), (Key::Digit2, '2'), (Key::Digit3, '3'), (Key::Digit4, '4'),
            (Key::Digit5, '5'), (Key::Digit6, '6'), (Key::Digit7, '7'), (Key::Digit8, '8'), (Key::Digit9, '9')] { if win.is_key_pressed(k) { dkeys.push(c) } }
        // a waiting dialog opens unless actually playing (a pause or a break is not), or over the extended chat
        let (dsounds, pick) = dlg.update(now, mouse, (press && was_open, release), if was_open { &dkeys } else { &[] }, win.get_size(), self.playing.get() && !self.chat.borrow().extended());
        self.dialog_pick.set(pick);
        if pick == Some("dl-abort") { self.dialog_pick.set(None); if let Some(id) = self.dl_abort.take() { self.downloads.borrow_mut().abort(id) } }
        if let Some(p) = pick.filter(|p| p.starts_with("profile-")) { self.dialog_pick.set(None); drop(dlg); self.profile_pick(p); dlg = self.dialogs.borrow_mut() }
        if let Some(p) = pick.filter(|p| p.starts_with("uprof-")) {
            self.dialog_pick.set(None);
            let id = self.profile_user.get();
            if p == "uprof-view" { open_url(&format!("{}/users/{id}", osm_render::bancho::web("osu"))) } else {
                let mut o = self.opts.borrow_mut();
                let outs = self.chat.borrow_mut().user_action(p, id, &mut o.cfg, now);
                drop(dlg);
                self.chat_out(outs, win, now, &mut o);
                dlg = self.dialogs.borrow_mut();
            }
        }
        if pick == Some("dl-redownload") { self.dialog_pick.set(None); if let Some((m, nv)) = self.redownload.borrow_mut().take() { self.start_row_download(win, m, nv, true) } }
        self.poll_downloads(win);
        self.poll_online(win, mode);
        self.poll_discord(mode);
        // hovers go through the UI sound throttle, the confirm click does not
        for n in dsounds { if n != "click-short" || self.ui_sound() { pitched(n, 1.0) } }
        drop(dlg);
        if pick == Some("delete-unranked") { self.dialog_pick.set(None); self.lib(LibOp::DeleteUnranked, win.get_size().1 as f32) }
        if pick == Some("account-create") { self.dialog_pick.set(None); self.account.borrow_mut().show(now) }
        if pick == Some("account-reset") { self.dialog_pick.set(None); open_url(&format!("{}/home/password-reset", osm_render::bancho::web("osu"))) }
        if pick == Some("skin-preview") { self.dialog_pick.set(None); self.lib(LibOp::SkinPreview, win.get_size().1 as f32) }
        let mut o = self.opts.borrow_mut();
        // stable's Alt + wheel is bound above the options, chat, dialogs and online layers (`AltOverrides`), and the wheel over a volume
        // knob above everything (`Highest`): it's the volume's everywhere
        let to_volume = alt_held(win) || self.vol.borrow().knob_at(now, mouse, win.get_size(), self.playing.get(), self.paused.get()).is_some();
        let wheel = if to_volume { 0.0 } else { win.wheel() };
        let mut kb = self.keybinds.borrow_mut();
        let kb_open = kb.active();
        if kb_open {
            let ki = osm_render::keybinds::In { mouse, left: buttons & 3 != 0, wheel, key: win.first_xna_pressed() };
            for n in kb.update(now, &ki, win.get_size(), &mut o) { pitched(n, 1.0) }
        }
        // the osu!mania layout dialog: every key goes to it
        let mut ml = self.mania_layout.borrow_mut();
        let ml_open = ml.active();
        if ml_open {
            let mi = osm_render::mania_layout::In { mouse, left: buttons & 3 != 0, key: win.first_xna_pressed() };
            for n in ml.update(now, &mi, win.get_size(), &mut o) { pitched(n, 1.0) }
            if std::mem::take(&mut ml.skin_saved) { osm_assets::forget_listings(); self.force_reskin.set(true) }
        }
        drop(ml);
        // the collections dialog: mouse and keyboard while it's open, typing into its focused box
        let mut cd = self.collections.borrow_mut();
        let cd_open = cd.active();
        if cd_open {
            let digit = [Key::Digit1, Key::Digit2].iter().position(|&k| win.is_key_pressed(k)).map(|d| d + 1);
            let ci = osm_render::collections::In { mouse, buttons, wheel, edits: win.edits(),
                enter: win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter), escape: win.is_key_pressed(Key::Escape), digit };
            for n in cd.update(now, &ci, win.get_size()) { if n != "click-short" || self.ui_sound() { pitched(n, 1.0) } }
        }
        drop(cd);
        let ac_open = self.account_frame(win, now, mouse, buttons, &pitched, &mut o);
        let cd = self.collections.borrow();
        let mut ms = self.mod_select.borrow_mut();
        let ms_open = ms.active();
        if ms_open {
            let shift = win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight);
            let mi = osm_render::modselect::In { mouse, buttons, key: win.first_xna_pressed(), shift };
            let mut m = self.mods.get();
            // osmium's speed slider: the RateDoubleTime / RateHalfTime settings, written back when moved
            ms.rates = osm_render::extras::enabled().then(|| user_rates(&o.cfg));
            let before = ms.rates;
            // all of its sounds go through the UI sound throttle except the option click
            for n in ms.update(now, &mi, win.get_size(), &o.binds, &mut m) { if (self.ui_voice(n).0 == "click-short-confirm" && self.active.get()) || self.ui_sound() { pitched(n, if n == "sliderbar" { ms.slider_pitch(m) } else { 1.0 }) } }
            self.mods.set(m);
            if let Some((dt, ht)) = ms.rates.filter(|_| ms.rates != before) { o.cfg.set("RateDoubleTime", format!("{dt:.2}")); o.cfg.set("RateHalfTime", format!("{ht:.2}")) }
        }
        let dialog = was_open || self.dialogs.borrow().active() || kb_open || ms_open || ml_open || cd_open || ac_open;
        // the chat (its own input layer over the screens and the options panel; the channel list takes everything, like a dialog)
        let (chat_keys, chat_mouse, chat_wheel, chat_in_bounds, chat_tip) = self.chat_frame(win, now, mouse, dialog || kb_open || ml_open, to_volume, &mut o, &pitched);
        let dialog = dialog || chat_mouse && self.chat.borrow().modal();
        let o_blank = chat_keys || chat_mouse;
        // Ctrl+O opens the panel outside gameplay
        let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
        let ctrl_o = ctrl && win.is_key_pressed(Key::KeyO) && mode != volume::Mode::Play && !dialog;
        if ctrl_o { o.open(now) }
        let hit = |c| !dialog && (win.is_key_pressed(c) || win.key_repeats(c) > 0);
        let oi = if dialog || o_blank { options::In { mouse: if chat_mouse || dialog { (-1e4, -1e4) } else { mouse }, left: !chat_mouse && !dialog && buttons & 3 != 0, wheel: 0.0, edits: &[], escape: false, left_key: false, right_key: false } } else {
            options::In { mouse, left: buttons & 3 != 0, wheel, edits: win.edits(), escape: win.is_key_pressed(Key::Escape), left_key: hit(Key::ArrowLeft), right_key: hit(Key::ArrowRight) } };
        if dialog { o.other_input(now, mouse, buttons != 0 || win.wheel() != 0.0 || !win.edits().is_empty() || win.first_xna_pressed().is_some()) }
        let (sounds, took) = o.update(now, &oi, win.get_size());
        // the button shows the dialog over the panel (which stays open under it, like stable's)
        let clicked = o.take_clicked();
        if clicked.as_deref() == Some("options_input_keybindings") { kb.show(now) }
        // the sign-in section: "Logged in as" opens the profile, the spinner signs out (stable's PerformLogout)
        if clicked.as_deref() == Some("options_logout") {
            self.online.borrow().net.send(online::Cmd::Logout);
            osm_render::bancho::update_me(|m| *m = None);
            o.logout();
            o.set_login(options::Login::Form);
        }
        let profile = clicked.as_deref() == Some("options_loggedin");
        if clicked.is_some() && clicked == Some(o.l("Options_CreateAnAccount").to_lowercase()) { self.create_account_pressed(now) }
        drop(kb);
        // the wheel: the panel's or a dialog's; over the chat only its scroll areas take it
        let wheel_took = took || dialog || chat_wheel;
        let took = took || dialog || chat_mouse;
        // DetectPerformanceIssues: the scan runs while the option is on and no play is running; a find is an orange notification
        self.perf_scan.store(o.cfg.bool("DetectPerformanceIssues", true) && !self.playing.get(), Relaxed);
        if let Ok(app) = self.perf_found.lock().unwrap().try_recv() {
            self.notes.borrow_mut().show(&o.l("GameBase_DetectedBackgroundApp").replace("{0}", app), [255, 165, 0], 10000.0, None, now, win.get_size().1 as f32);
        }
        // CompatibilityContext changed: the game restarts (on the other kind of GL context)
        let compat = o.cfg.bool("CompatibilityContext", false);
        // (the menu runs its own exit sequence for it)
        // (so does the Threading mode: which thread runs what is set up at start)
        let threaded = multi_threaded(&o.cfg);
        // (and HDR output: the window's buffers are chosen when it opens)
        let hdr = hdr_output(&o.cfg);
        if (compat != self.compat.replace(compat)) | (threaded != self.threaded.replace(threaded)) | (hdr != self.hdr.replace(hdr)) && !self.restart.replace(true) && self.screen.get() != Screen::Menu { self.start_exit() }
        // "Use lazer skin layouts" changed: the skin reloads with or without its layout
        if osm_render::hud_layout::set_enabled(o.cfg.bool("LazerSkinLayout", true)) { self.force_reskin.set(true) }
        // the hit object brightness (osmium's own; stable's 100 % with LEGACY=1): below 100 % the objects dimmed; past it, as far as gameplay
        // has the screen raised by now (`game`, eased by `brightness`), the frame drawn at 1/that of the light and the objects at full
        // osmium's instafade (off with LEGACY=1)
        osm_render::skinned::set_instafade(osm_render::extras::enabled() && o.cfg.bool("Instafade", false));
        let lift = osm_render::brightness::lift();
        let k = self.object_k.get();
        osm_render::skinned::set_object_brightness(if k < 1.0 { k } else { lift });
        osm_render::gpu::set_frame_dim(1.0 / lift);
        // the resolution list (Options > Graphics), and a size picked from it (`GameBase.SetScreenSize`, saved for the current mode)
        if o.is_open() {
            let (fs, lb) = (o.cfg.bool("Fullscreen", true), o.cfg.bool("Letterboxing", o.cfg.bool("Fullscreen", true)));
            let cur = self.display.get().map_or((9999, 9999), |d| (d.game.0 as u32, d.game.1 as u32));
            let (list, sel) = resolution_options(&self.modes, fs, lb, win.desktop_size(), cur, |k| o.l(k));
            o.set_resolutions(list, sel);
            o.gles = win.gles();
            o.set_unavailable(&unavailable_options(win));
            // the device list is read when the panel opens and when compatibility mode switches the audio API (stable: on every device
            // set-up); enumerating every frame costs too much
            let compat = o.cfg.bool("AudioCompatibility", false);
            if self.opts_shown.replace(Some(compat)) != Some(compat) { osm_audio::set_output(o.cfg.str("AudioDevice").unwrap_or(""), compat); o.set_audio_devices(osm_audio::output_devices()) }
        } else { self.opts_shown.set(None) }
        // the audio output follows the options at once (stable re-initialises BASS on the device; the track carries on)
        osm_audio::set_output(o.cfg.str("AudioDevice").unwrap_or(""), o.cfg.bool("AudioCompatibility", false));
        if let Some((w, h)) = o.take_resolution().and_then(|r| { let (a, b) = r.split_once('x')?; Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)) }) {
            let (kw, kh) = if o.cfg.bool("Fullscreen", true) { ("WidthFullscreen", "HeightFullscreen") } else { ("Width", "Height") };
            o.cfg.set(kw, w.to_string());
            o.cfg.set(kh, h.to_string());
        }
        // stable targets Windows 8.1+, where only raw input applies a sensitivity: turning RawInput off resets MouseSpeed;
        // a MouseSpeed other than 1 without it (changed, or at load) turns RawInput on
        let (raw, sens) = (o.cfg.bool("RawInput", false), o.cfg.num("MouseSpeed", 1.0));
        let (raw0, sens0) = self.raw_cfg.replace((raw, sens));
        if raw0 && !raw { o.cfg.set("MouseSpeed", "1".into()); self.raw_cfg.set((false, 1.0)) }
        else if !raw && sens != 1.0 && sens != sens0 {
            o.cfg.set("RawInput", "1".into());
            self.raw_cfg.set((true, sens));
            self.notes.borrow_mut().show(&o.l("Options_Input_RawInputRequired"), [255, 69, 0], 10000.0, None, now, win.get_size().1 as f32);
        }
        self.tip.borrow_mut().set(chat_tip.or_else(|| o.tooltip()).or_else(|| ms.tooltip(o.strings())).or_else(|| cd.tooltip().map(str::to_string)).or_else(|| self.play_tip.borrow_mut().take()).as_deref(), now);
        drop((ms, cd));
        if profile { drop(o); self.user_panel(mode == volume::Mode::Menu); o = self.opts.borrow_mut() }
        let (act, on_note) = self.notes.borrow_mut().update(now, mouse, !dialog && buttons & 3 != 0, win.get_size(), blocked, quiet, self.playing.get());
        // Music / master back to their defaults if 0
        if let Some(u) = act.as_deref().and_then(|a| a.strip_prefix("url:")) { open_url(u) }
        // shortcut: opens the file's folder (stable on Windows also selects the file in Explorer)
        if let Some(f) = act.as_deref().and_then(|a| a.strip_prefix("file:")) { if let Some(d) = Path::new(f).parent() { open_url(&d.to_string_lossy()) } }
        if let Some(c) = act.as_deref().and_then(|a| a.strip_prefix("chatclick:")) {
            let (me, me_id) = osm_render::bancho::ME.read().unwrap().as_ref().map_or((String::new(), 0), |m| (m.name.clone(), m.id));
            let ci = osm_render::chat::In { mouse: (-1.0, -1.0), buttons: 0, wheel: 0.0, edits: &[], keys: Default::default(), size: win.get_size(), connected: self.online.borrow().connected,
                logged_in: o.has_login(), me: &me, me_id, screen: osm_render::chat::Screen::Other, dialog: false, options_open: o.is_open(), active: true, idle_ms: 0.0, mouse_taken: true };
            let mut o2 = o;
            let f = self.chat.borrow_mut().clicked(c, &mut o2.cfg, &ci, now);
            self.chat_out(f.out, win, now, &mut o2);
            o = o2;
        }
        if act.as_deref() == Some("restore-volume") { for (i, d) in [(osm_audio::MUSIC, 80), (osm_audio::MASTER, 100)] { if osm_audio::VOLUME[i].load(Relaxed) == 0 { osm_audio::VOLUME[i].store(d, Relaxed) } } }
        // (a notification takes the mouse but not the wheel: stable binds no wheel handler for them)
        let took = took || (on_note && mode != volume::Mode::Play);
        // the osu!direct panel (over the screen, under the dialogs): a clicked row asks to cancel its download
        let mut items = self.downloads.borrow().items();
        items.extend(self.import_rows.borrow().iter().cloned());
        let mut panel = self.dl_panel.borrow_mut();
        // (playing unpaused, not watching: the beatmap dialog closes)
        if mode == volume::Mode::Play && !self.paused.get() && !self.ripple_play.get().1 { panel.hide_response(now, true) }
        let pi = osm_render::downloads::In { items: &items, mouse, pressed: !took && press, released: release, wheel: if wheel_took { 0.0 } else { wheel }, size: win.get_size(),
            in_direct: self.in_direct.get(), responding: panel.responding().is_some(), playing: self.playing.get(), quiet: self.playing.get() && !o.cfg.bool("PopupDuringGameplay", true) };
        panel.update(now, &pi);
        // (hovers through the UI sound throttle)
        for n in panel.take_sounds() { if n != "click-short" || self.ui_sound() { pitched(n, 1.0) } }
        let over_panel = panel.over(now, mouse, win.get_size());
        let (took, wheel_took) = (took || over_panel, wheel_took || over_panel);
        let events = panel.take_events();
        drop(panel);
        drop(o);
        for e in events {
            use osm_render::downloads::Event;
            match e {
                // (an Import tab's ticked set: untick it)
                Event::Abort(id) if id & osm_render::direct::IMPORT_ROW != 0 => self.import_unpicks.borrow_mut().push(id),
                Event::Abort(id) => self.ask_abort(id),
                // (not while a Player is up: stable's `Player.Instance` check; the dialog still closes)
                Event::GoTo(set) => if self.screen.get() != Screen::Play { self.goto_set.set(Some(set)) },
                Event::Download(m, nv) => self.start_row_download(win, m, nv, false),
                Event::Url(u) => open_url(&u),
                Event::Import(m) => self.import_picks.borrow_mut().push(m.server_file),
                Event::Closed => self.stop_preview(),
            }
        }
        // the preview stops at its end
        let ended = self.preview_audio.borrow().as_ref().is_some_and(|p| p.1.song_time() >= p.2);
        if ended { self.stop_preview() }
        self.preview_tick();
        let o = self.opts.borrow_mut();
        // Ctrl+O is the panel's: the menu must not also see its O key
        let took = took || ctrl_o;
        self.opts_took.set(took || chat_keys);
        for (n, p) in sounds { // all of the panel's sounds go through the UI sound call except the checkbox toggle (played elsewhere, not traced)
        if self.ui_voice(n).0.starts_with("check-") || self.ui_sound() { pitched(n, p) } }
        let mut vol = self.vol.borrow_mut();
        vol.wheel_disabled = o.cfg.bool("MouseDisableWheel", false);
        // the cursor's size: the option, times the automatic sizing while playing
        let auto = if mode == volume::Mode::Play { self.cursor_auto.get() } else { 1.0 };
        osm_render::skinned::set_cursor_size(o.cfg.num("CursorSize", 1.0).clamp(0.1, 2.0) as f32 * auto);
        // (the chat's typing keeps Up / Down for its history)
        // input handling off (the welcome sequence, exiting): stable reads no wheel, buttons or keys at all, so the volume can't change
        let off = self.no_input.get() || exiting;
        let k = |c| if took || chat_keys || off { (false, 0) } else { (win.is_key_pressed(c), win.key_repeats(c)) };
        let kx = |n| if took || chat_keys || off { (false, 0) } else { win.xna_hits(n) };
        // (the wheel: not over the chat or with it extended unless Alt is held, stable's `ValidInCurrentMode`)
        let i = volume::In { mouse, buttons: if took || off { 0 } else { win.mouse_buttons() }, wheel: if off || (!to_volume && (wheel_took || chat_in_bounds || self.chat.borrow().extended())) { 0.0 } else { win.wheel() }, alt: alt_held(win),
            keys: [kx(o.binds.key(VOLUME_UP)), kx(o.binds.key(VOLUME_DOWN)), k(Key::ArrowLeft), k(Key::ArrowRight)], size: win.get_size(), paused: self.paused.get(), playing: self.playing.get(),
            arrows_play: self.playing.get() && [OSM_LEFT, OSM_RIGHT].iter().any(|&b| matches!(o.binds.key(b), "Left" | "Right")) };
        let (ticks, taken) = vol.update(now, mode, &i);
        if let Some(&p) = ticks.last() { pitched("sliderbar", p) }
        drop((vol, o));
        if let Some(c) = clicked { self.options_button(&c, win) }
        volume::Taken { keys: taken.keys || took || exiting || chat_keys, mouse: taken.mouse || took || exiting, wheel: taken.wheel || wheel_took || exiting }
    }

    /// One frame of the chat: its keys (F8 / F9 and typing while it shows), its mouse, and its requests. Returns (keys taken, mouse
    /// taken, wheel taken, cursor over the chat's background, tooltip). `blocked`: a dialog has the input; `to_volume`: the wheel is the volume's.
    fn chat_frame(&self, win: &Window, now: f64, mouse: (f32, f32), blocked: bool, to_volume: bool, o: &mut Options, pitched: &dyn Fn(&str, f32)) -> (bool, bool, bool, bool, Option<String>) {
        use osm_render::chat::{Keys, Screen as CS};
        // offline there is no chat: F8 / F9 do nothing
        if osm_render::bancho::offline() { return (false, false, false, false, None) }
        let p = |k: Key| !blocked && win.is_key_pressed(k);
        let held = |a: Key, b: Key| win.is_key_down(a) || win.is_key_down(b);
        let rep = |k: Key| !blocked && (win.is_key_pressed(k) || win.key_repeats(k) > 0);
        let digits = [Key::Digit0, Key::Digit1, Key::Digit2, Key::Digit3, Key::Digit4, Key::Digit5, Key::Digit6, Key::Digit7, Key::Digit8, Key::Digit9].map(p);
        // (`blocked` covers the key bindings and mania layout dialogs too: they're borrowed by the caller)
        let keys = Keys { toggle: !blocked && win.is_xna_pressed(o.binds.key(osm_render::bindings::TOGGLE_CHAT)),
            extended: !blocked && win.is_xna_pressed(o.binds.key(osm_render::bindings::TOGGLE_EXTENDED_CHAT)),
            enter: p(Key::Enter) || p(Key::NumpadEnter), escape: p(Key::Escape), tab: p(Key::Tab), up: rep(Key::ArrowUp), down: rep(Key::ArrowDown),
            page_up: p(Key::PageUp), page_down: p(Key::PageDown), left: p(Key::ArrowLeft), right: p(Key::ArrowRight), w: p(Key::KeyW), n: p(Key::KeyN), p: p(Key::KeyP), digits,
            ctrl: held(Key::ControlLeft, Key::ControlRight), shift: held(Key::ShiftLeft, Key::ShiftRight), alt: held(Key::AltLeft, Key::AltRight),
            page_repeat: if blocked { (0, 0) } else { (win.key_repeats(Key::PageUp), win.key_repeats(Key::PageDown)) } };
        let screen = match self.screen.get() {
            Screen::Menu => CS::Menu { idle: self.menu_idle.get() },
            Screen::Play => { let (_, watching) = self.ripple_play.get(); let (skippable, paused) = self.chat_play.get();
                CS::Play { playing: self.playing.get(), paused, skippable, watching, cinema: self.mods.get() & osm_render::modselect::CINEMA != 0 } }
            Screen::Rank => CS::Rank, Screen::Direct => CS::Direct, Screen::Import => CS::Import, _ => CS::Other,
        };
        let (me, me_id) = osm_render::bancho::ME.read().unwrap().as_ref().map_or((String::new(), 0), |m| (m.name.clone(), m.id));
        let connected = self.online.borrow().connected;
        if win.mouse_buttons() != 0 || !win.edits().is_empty() || win.first_xna_pressed().is_some() { self.last_input.set(now) }
        let ci = osm_render::chat::In { mouse, buttons: if blocked { 0 } else { win.mouse_buttons() }, wheel: if blocked || to_volume { 0.0 } else { win.wheel() }, edits: if blocked { &[] } else { win.edits() },
            keys, size: win.get_size(), connected, logged_in: o.has_login(), me: &me, me_id, screen, dialog: blocked || self.dialogs.borrow().active(), options_open: o.is_open(),
            active: win.focused(), idle_ms: now - self.last_input.get(), mouse_taken: blocked };
        let f = self.chat.borrow_mut().update(now, &ci, &mut o.cfg);
        self.online.borrow().net.set_chat_open(self.chat.borrow().visible());
        for n in &f.sounds { if *n != "click-short" || self.ui_sound() { pitched(n, 1.0) } }
        self.chat_out(f.out, win, now, o);
        (f.keys_taken, f.mouse_taken, f.wheel_taken, f.in_bounds, f.tooltip)
    }

    /// The chat's requests.
    fn chat_out(&self, outs: Vec<osm_render::chat::Out>, win: &Window, now: f64, o: &mut Options) {
        use osm_render::chat::Out;
        let h = win.get_size().1 as f32;
        for x in outs {
            let ui = self.online.borrow();
            match x {
                Out::Packet(id, p) => ui.net.send(online::Cmd::Packet(id, p)),
                Out::Presence(ids) => ui.net.send(online::Cmd::Presence(ids)),
                Out::PresenceAll => ui.net.send(online::Cmd::PresenceAll),
                Out::Avatar(id) => ui.net.send(online::Cmd::Avatar(id)),
                Out::Notify { text, colour, ms, click } => {
                    let action = click.map(|c| if c.starts_with("file:") { c } else { format!("chatclick:{c}") });
                    self.notes.borrow_mut().show(&text, colour, ms, action, now, h)
                }
                Out::Massive(t, ms) => self.notice.borrow_mut().show(&t, ms, now, h),
                Out::Url(u) => open_url(&u),
                Out::Profile(id, extras) => { drop(ui); self.profile_for(id, extras, o) }
                Out::ShowLogin => o.open_login(now),
                Out::CloseOptions => if o.is_open() { o.set_open(false, now) },
                Out::MarkRead(c) => {
                    let url = format!("{}/web/osu-markasread.php?u={}&h={}&channel={}", osm_render::bancho::web("osu"), o.cfg.str("Username").unwrap_or(""), o.password.clone().unwrap_or_default(), c.replace('#', "%23"));
                    std::thread::spawn(move || { let _ = http_get(&url); });
                }
                // shortcut: the window doesn't flash (no taskbar attention request); the sound plays
                Out::Flash => if o.cfg.bool("ChatAudibleHighlight", true) { if let Some(s) = self.bank.named("match-start") { self.ui_sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) } },
            }
        }
    }

    /// A user's profile dialog (stable's `UserProfile`): your own is the user panel's; others: View Profile, Start Chat, Add / Cancel
    /// Friend, Ignore / Unignore (`extras`: opened from a name in the chat, not a user panel), Close; the user's panel at the top.
    fn profile_for(&self, id: i32, extras: bool, o: &mut Options) {
        use osm_render::dialog::*;
        let me = osm_render::bancho::ME.read().unwrap().as_ref().map_or(0, |m| m.id);
        if id == me { return self.user_panel_with(self.screen.get() == Screen::Menu, o) }
        let chat = self.chat.borrow();
        let Some(u) = chat.users.get(&id) else { return };
        self.profile_user.set(id);
        // shortcut: no Start / Stop Spectating (spectating isn't ported), no Report User (its dialog isn't), no invite (no multiplayer)
        let mut d = Dialog::new("").with_panel(id).opt(o.l("UserProfile_ViewProfile"), [58, 110, 165], Some("uprof-view")).opt(o.l("UserProfile_StartChat"), [147, 112, 219], Some("uprof-chat"))
            .opt(o.l(if u.friend { "UserProfile_CancelFriendship" } else { "UserProfile_AddFriend" }), [255, 192, 203], Some("uprof-friend"));
        if extras && id > 0 { d = d.opt(o.l(if chat.ignored(&u.name) { "UserProfile_UnignoreUser" } else { "UserProfile_IgnoreUser" }), [128, 128, 128], Some("uprof-ignore")) }
        d = d.opt(o.l("General_Close"), [169, 169, 169], None);
        drop(chat);
        self.dialogs.borrow_mut().show(d);
    }

    /// `osm_assets::import` failures, as stable's default-overload notifications
    fn import_notices(&self, win: &Window, failures: Vec<osm_assets::import::Failure>) {
        use osm_assets::import::Failure;
        let (now, h) = (self.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        let o = self.opts.borrow();
        for f in failures {
            let text = match f {
                Failure::Corrupt(n) => o.l("BeatmapImport_FileCorrupt").replace("{0}", &n),
                Failure::InUse(n) => o.l("BeatmapImport_FileInUse").replace("{0}", &n),
                Failure::PathTooLong(n) => format!("File path is too long. Consider renaming the file or containing directory. \nFile: {n}"),
                Failure::Extract(names) => names.iter().fold("Error extracting files: \n".to_string(), |s, n| s + n + "\n"),
                Failure::Skin(n) => format!("Unable to import skin \"{n}\"."),
                Failure::MoveTooLong(n) => { self.notes.borrow_mut().show(&format!("Error moving {n}. Path is too long."), notification::RED, 1000.0, None, now, h); continue }
                Failure::Move(n) => format!("Error moving file {n}"),
            };
            self.notes.borrow_mut().show_default(&text, now, h);
        }
    }

    /// Songs/ watcher events: a change at the root sets the import flag unless already set;
    /// a change in a folder adds it to the changed list (folders are read whole: the one directly under Songs/) and sets the flag. Each
    /// shows `BeatmapManager_NewBeatmapDetected` for 2000 ms in song select.
    /// Per frame (from `volume`): the download queue; messages for what started / finished.
    fn poll_downloads(&self, win: &Window) {
        // a finished download: match-confirm on success (not while playing with popups off), the notifications on failure
        let login = { let o = self.opts.borrow(); (o.cfg.str("Username").unwrap_or("").to_string(), o.password.clone().unwrap_or_default()) };
        let (started, finished) = self.downloads.borrow_mut().update(self.inst, &login);
        let (now, h) = (self.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        // a row's download: "Downloading <title>" (centre, 1000 ms, not in play) when it starts, "Finished downloading <title>" (white, 3 s)
        for (set, title) in started {
            if self.row_dls.borrow().contains(&set) && self.mode.get() != volume::Mode::Play { self.notice.borrow_mut().show(&format!("Downloading {title}"), 1000.0, now, h) }
        }
        for (set, title, d) in finished {
            let mut n = self.notes.borrow_mut();
            if self.row_dls.borrow_mut().remove(&set) {
                let ok = matches!(d, Some(downloads::Done::Ok));
                if ok { n.show(&format!("Finished downloading {title}"), [255; 3], 3000.0, None, now, h) }
                self.dl_events.borrow_mut().push((set, Some(ok)));
            }
            match d {
                Some(downloads::Done::Ok) => if !(self.playing.get() && !self.opts.borrow().cfg.bool("PopupDuringGameplay", true)) {
                    if let Some(s) = self.bank.named("match-confirm") { self.ui_sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
                },
                // clicking it opens the set's download page
                Some(downloads::Done::NotAvailable(set)) => n.show(&self.opts.borrow().l("OsuDirect_DownloadNotAvailable"), [139, 0, 0], 4000.0, Some(format!("url:{}/d/{set}", osm_render::bancho::web("osu"))), now, h),
                Some(downloads::Done::Failed) => n.show_default("osu!direct download failed. Please check your connection and try again!", now, h),
                Some(downloads::Done::NotWriteable) => n.show_default("osu!Direct download failed because the file already exists in your songs folder and is not writeable.", now, h),
                None => {}
            }
        }
        // imports from osu!(stable) / osu!(lazer): each set to the open osu!direct; a finished batch: "Imported X maps from osu!" with
        // osu!direct's download sound (failures: a notification of their own)
        for m in self.import_chan.1.try_iter() {
            match m {
                CopyMsg::One(src, folder, ok) => if self.in_direct.get() { self.import_events.borrow_mut().push((src, folder, ok)) },
                CopyMsg::Progress(src, folder, p) => if self.in_direct.get() { self.import_progress.borrow_mut().push((src, folder, p)) },
                CopyMsg::Batch(ok, failed) => {
                    let mut n = self.notes.borrow_mut();
                    if !ok.is_empty() {
                        // "Imported Artist - Title" (one), "Imported 15 beatmaps" (more), white 3 s as osu!direct's "Finished downloading …"
                        let text = if let [one] = &ok[..] { format!("Imported {one}") } else { format!("Imported {} beatmaps", ok.len()) };
                        n.show(&text, [255; 3], 3000.0, None, now, h);
                        if !(self.playing.get() && !self.opts.borrow().cfg.bool("PopupDuringGameplay", true)) {
                            if let Some(s) = self.bank.named("match-confirm") { self.ui_sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
                        }
                    }
                    if failed > 0 { n.show_default(&format!("Couldn't import {failed} {}", if failed == 1 { "beatmap" } else { "beatmaps" }), now, h) }
                }
            }
        }
    }

    /// Options' "Create an account": with a name in osu!.db, first stable's one-account-per-person warning.
    fn create_account_pressed(&self, now: f64) {
        use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
        let name = &self.last_username;
        if name.is_empty() { return self.account.borrow_mut().show(now) }
        let img = self.builtin.iter().find_map(|r| r.image("dontmulti@2x")).map(|i| (i, 2.0)).or_else(|| self.builtin.iter().find_map(|r| r.image("dontmulti")).map(|i| (i, 1.0)));
        let d = Dialog::new(format!("Are you {name}? osu! has a policy of one account per person!\n\nPlease be aware that creating more than one account per person may result in permanent deactivation of all accounts."));
        let d = match img { Some((i, sc)) => d.with_image(Arc::new(i), sc), None => d };
        self.dialogs.borrow_mut().show(d.buttons_at(260.0)
            .opt(format!("I am not {name}"), ORANGE_RED, Some("account-create"))
            .opt("I've forgotten my password!", [147, 112, 219], Some("account-reset"))
            .opt("I will use my existing account", YELLOW_GREEN, None));
    }

    /// The account creation dialog's frame: its input while open, its requests (sent on a thread) and their replies. Returns whether it
    /// is open (it takes all input then).
    fn account_frame(&self, win: &Window, now: f64, mouse: (f32, f32), buttons: i32, pitched: &dyn Fn(&str, f32), o: &mut Options) -> bool {
        use osm_render::account::{Event, In, Reply};
        let mut ad = self.account.borrow_mut();
        while let Ok((id, check, [user, email, pass], reply)) = self.account_replies.1.try_recv() { ad.finish(id, check, &user, &email, &pass, reply, now) }
        ad.tick(now);
        let open = ad.active();
        if open {
            let digit = [Key::Digit1, Key::Digit2].iter().position(|&k| win.is_key_pressed(k)).map(|d| d + 1);
            let i = In { mouse, buttons, edits: win.edits(), enter: win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter),
                escape: win.is_key_pressed(Key::Escape), tab: win.is_key_pressed(Key::Tab), digit };
            for n in ad.update(now, &i, win.get_size()) { if n != "click-short" || self.ui_sound() { pitched(n, 1.0) } }
        }
        let h = win.get_size().1 as f32;
        for e in ad.take_events() {
            match e {
                Event::Request { id, check, username, email, password } => {
                    let tx = self.account_replies.0.clone();
                    // shortcut: like signing in, nothing goes to the official server; without a custom one the request isn't sent
                    if osm_render::bancho::server().is_none() || cfg!(target_os = "wasi") {
                        if !check { self.notes.borrow_mut().show("No bancho server is set. Start osmium with --devserver <domain> (or OSMIUM_SERVER=<domain>) to create an account.", [255, 0, 0], 10000.0, None, now, h) }
                        let _ = tx.send((id, check, [username, email, password], Reply::NotSent));
                        continue;
                    }
                    std::thread::spawn(move || { let r = register(&username, &email, &password, check); let _ = tx.send((id, check, [username, email, password], r)); });
                }
                Event::Massive(t, ms) => self.notice.borrow_mut().show(&t, ms, now, h),
                Event::ClearMassive => self.notice.borrow_mut().clear(now),
                Event::Notify(t) => self.notes.borrow_mut().show_default(&t, now, h),
                Event::OpenUrl(u) => open_url(&u),
                Event::Login(user, pass) => o.login_with(user, pass),
            }
        }
        open
    }

    /// Sign in (stable's bancho connect): with the saved login at start-up (`typed` None) or the one just typed in the options; the
    /// options show the spinner meanwhile. Without a server: a notification says how to set one, and the password is dropped.
    fn sign_in(&self, typed: Option<(String, String)>, h: f32) {
        let mut o = self.opts.borrow_mut();
        if !o.has_login() { return }
        let ui = self.online.borrow();
        if !ui.net.enabled() {
            if typed.is_some() {
                o.password = None;
                let now = self.t0.elapsed().as_secs_f64() * 1000.0;
                self.notes.borrow_mut().show("No bancho server is set. Start osmium with --devserver <domain> (or OSMIUM_SERVER=<domain>) to sign in.", [255, 0, 0], 10000.0, None, now, h);
            }
            return;
        }
        let (user, pass_md5) = (o.cfg.str("Username").unwrap_or("").to_string(), o.password.clone().unwrap_or_default());
        ui.net.send(online::Cmd::Login { user, pass_md5, city: o.cfg.bool("DisplayCityLocation", false), block_pms: o.cfg.bool("BlockNonFriendPM", false) });
        // stable's OptionSpinner: one of the first four default colours
        const COLOURS: [[u8; 3]; 4] = [[255, 192, 0], [0, 202, 0], [18, 124, 255], [242, 24, 57]];
        o.set_login(options::Login::Connecting(COLOURS[rng().next_range(0, 4) as usize]));
    }

    /// Per frame: the connection's events (status box, notifications, the signed-in user), a sign-in typed in the options, input
    /// activity (idle time / AFK) and the user's status for the server.
    fn poll_online(&self, win: &Window, mode: volume::Mode) {
        use osm_render::bancho;
        let (now, h) = (self.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        let typed = self.opts.borrow_mut().take_login();
        if typed.is_some() { self.sign_in(typed, h) }
        let mut ui = self.online.borrow_mut();
        if !ui.net.enabled() { return }
        let mouse = win.get_mouse_pos();
        if mouse != ui.mouse || win.mouse_buttons() != 0 || !win.edits().is_empty() || win.first_xna_pressed().is_some() { ui.net.activity() }
        ui.mouse = mouse;
        let me_id = bancho::ME.read().unwrap().as_ref().map(|m| m.id);
        for e in ui.net.poll() {
            // avatars go to the users list (where profile dialogs draw them from); yours also to the user panel below
            let e = match e {
                online::Event::Avatar(id, img) if Some(id) != me_id => { self.chat.borrow_mut().avatar(id, img); continue }
                online::Event::Avatar(id, img) => { self.chat.borrow_mut().avatar(id, osm_assets::Image { w: img.w, h: img.h, rgba: img.rgba.clone() }); online::Event::Avatar(id, img) }
                e => e,
            };
            let mut o = self.opts.borrow_mut();
            // the chat sees the users, messages and channels
            {
                let mut chat = self.chat.borrow_mut();
                match &e {
                    online::Event::Chat(p, delay) => chat.incoming(p.clone(), *delay, now),
                    online::Event::Presence(p) => chat.presence(p.clone(), &o.cfg, now),
                    online::Event::Stats(st) => chat.stats(st.clone(), now),
                    online::Event::Connecting => chat.connecting(),
                    online::Event::Disconnected | online::Event::LoginRefused => { ui.connected = false; chat.disconnected(&mut o.cfg, now) }
                    online::Event::LoggedIn(_) => ui.connected = true,
                    _ => {}
                }
            }
            let text = |t: online::Text| match t { online::Text::Key(k) => o.l(k), online::Text::Lit(s) => s };
            match e {
                online::Event::StatusText(t) => { let t = text(t); ui.overlay.set_text(&t, now) }
                online::Event::StatusHidden => ui.overlay.set_visible(false, now),
                online::Event::Failing(f) => ui.overlay.set_failing(f, now),
                online::Event::Notify { text: t, colour, ms, url } => { let t = text(t); self.notes.borrow_mut().show(&t, colour, ms, url.map(|u| format!("url:{u}")), now, h) }
                online::Event::LoggedIn(id) => {
                    let name = o.cfg.str("Username").unwrap_or("").to_string();
                    bancho::update_me(|m| *m = Some(bancho::Me { id, name: name.clone(), flash: Some(Instant::now()), ..Default::default() }));
                    o.set_login(options::Login::SignedIn(name));
                    o.login_done(now);
                    // the user panel's stats (`User.Refresh`)
                    ui.net.send(online::Cmd::RequestStats);
                }
                online::Event::LoginRefused => {
                    o.password = None;
                    bancho::update_me(|m| *m = None);
                    o.set_login(options::Login::Form);
                    o.focus_password(now);
                }
                online::Event::Disconnected => {
                    let l = if o.has_login() { options::Login::Connecting([255, 192, 0]) } else { bancho::update_me(|m| *m = None); options::Login::Form };
                    o.set_login(l);
                }
                online::Event::Presence(p) if Some(p.user_id) == me_id => {
                    o.cfg.set("Username", p.name.clone());
                    let new_country = bancho::ME.read().unwrap().as_ref().is_some_and(|m| m.country != Some(p.country));
                    bancho::update_me(|m| if let Some(m) = m { m.name = p.name; m.country = Some(p.country); m.receive_presence(p.rank) });
                    // the skin layouts' `PlayerFlag`
                    if new_country { ui.net.send(online::Cmd::Flag(bancho::COUNTRY_CODES.get(p.country as usize).copied().unwrap_or("__").into())) }
                }
                online::Event::Privileges(p) => bancho::update_me(|m| if let Some(m) = m { m.privileges = p }),
                online::Event::Stats(s) if Some(s.user_id) == me_id => bancho::update_me(|m| if let Some(m) = m { m.receive_stats(s) }),
                online::Event::Avatar(id, img) if Some(id) == me_id => bancho::update_me(|m| if let Some(m) = m { m.avatar = Some(Arc::new(img)) }),
                online::Event::Flag(code, img) => bancho::update_me(|m| if let Some(m) = m.as_mut().filter(|m| m.country.and_then(|c| bancho::COUNTRY_CODES.get(c as usize)).is_some_and(|c| *c == code)) { m.flag = Some(Arc::new(img)) }),
                online::Event::Submitted(map, reply, complete, passed, body) => {
                    // stable's SubmissionComplete (the ranking's results)
                    if complete { *self.submission.borrow_mut() = Some((map.clone(), body)) }
                    // stable's answers to an error word
                    if let Some(osm_render::submit::Reply::Refused(word)) = &reply {
                        use osm_render::submit::ErrorAction as E;
                        match osm_render::submit::error_action(word) {
                            Some(E::Quiet) | None => {}
                            Some(E::Key(k)) => { let t = o.l(k); self.notes.borrow_mut().show_default(&t, now, h) }
                            Some(E::Text(t)) => self.notes.borrow_mut().show_default(t, now, h),
                            Some(E::PasswordReset) => ui.net.send(online::Cmd::SubmitAccount(true)),
                            Some(E::Verify) => ui.net.send(online::Cmd::SubmitAccount(false)),
                            Some(E::Beatmap) => {
                                let n = match self.sets.try_borrow_mut() { Ok(mut sets) => unsubmit(&mut sets, &map.0), Err(_) => { self.unsubmitted.borrow_mut().push(map.0.clone()); 0 } };
                                for _ in 0..n { let t = o.l("Score_ErrorBeatmap"); self.notes.borrow_mut().show_default(&t, now, h) }
                            }
                            // shortcut: stable then checks for game updates; there is no updater
                            Some(E::OldVersion) => { let t = o.l("Score_ErrorVersion"); self.notes.borrow_mut().show_default(&t, now, h) }
                        }
                    }
                    // stable's end of submission: the panel says so (unless its text changed since), a play that didn't pass (failed or quit)
                    // refreshes the stats (`User.Refresh` → `PullStats`: the panel flashes crimson for 3 s)
                    if complete {
                        let (busy, done) = (o.l("Score_SubmittingScore"), "Submission complete!".to_string());
                        bancho::update_me(|m| if let Some(m) = m.as_mut().filter(|m| m.info.as_ref() == Some(&busy)) { m.info = Some(done) });
                        if !passed {
                            bancho::update_me(|m| if let Some(m) = m { m.flash = Some(Instant::now()) });
                            ui.net.send(online::Cmd::RequestStats)
                        }
                    }
                }
                online::Event::SubmitRetry(minutes) => { let t = o.l("Score_SubmissionFailed").replace("{0}", &minutes.to_string()); self.notes.borrow_mut().show_default(&t, now, h) }
                _ => {}
            }
        }
        let st = self.status_now(mode);
        // song select sends every change (a new mode, the mods); elsewhere the server hears only when the action changes
        let select = mode == volume::Mode::Select;
        if ui.sent.as_ref().is_none_or(|(s, m)| *s != st || *m != select) {
            ui.net.send(online::Cmd::Status { status: st.clone(), force: select });
            ui.sent = Some((st, select));
        }
    }

    /// What the user is doing (stable's `UpdateStatus`): the play's map while playing or watching, osu!direct, else idle.
    fn status_now(&self, mode: volume::Mode) -> osm_render::bancho::Status {
        use osm_render::bancho::{action, Status};
        let mods = self.mods.get() as u32;
        match (mode, self.now_playing.borrow().as_ref()) {
            (volume::Mode::Play, Some((title, md5, id, gm, watching))) => Status {
                action: if watching.is_some() { action::WATCHING } else { action::PLAYING },
                text: watching.as_ref().map_or(title.clone(), |p| format!("{p} play {title}")), checksum: md5.clone(), mods, mode: *gm, beatmap_id: *id },
            _ if self.in_direct.get() => Status { action: action::OSU_DIRECT, mods, mode: last_play_mode(self) as u8, ..Status::default() },
            _ => Status { action: action::IDLE, mods, mode: last_play_mode(self) as u8, ..Status::default() },
        }
    }

    /// Per frame: Discord Rich Presence (cfg DiscordRichPresence) shows the user's status, AFK as bancho has it (signed in, 150 s
    /// without input).
    fn poll_discord(&self, mode: volume::Mode) {
        use osm_render::bancho;
        let (on, cfg_name) = { let o = self.opts.borrow(); (o.cfg.bool("DiscordRichPresence", true), o.cfg.str("Username").unwrap_or("").to_string()) };
        let mut d = self.discord.borrow_mut();
        d.set_enabled(on);
        if !on { return }
        let mut st = self.status_now(mode);
        let ui = self.online.borrow();
        if ui.connected && ui.net.idle_ms() > 150000.0 { st.action = bancho::action::AFK }
        let title = self.now_playing.borrow().as_ref().map_or(String::new(), |n| n.0.clone());
        let me = bancho::ME.read().unwrap();
        let me = me.as_ref().filter(|_| ui.connected);
        // offline: the cfg name, "Guest" without one (stable's user panel)
        let name = me.map_or(if cfg_name.is_empty() { "Guest" } else { &cfg_name }, |m| m.name.as_str());
        let rank = me.and_then(|m| m.stats.as_ref()).map_or(0, |s| s.rank);
        d.update(discord::activity(&st, &title, &discord::Player { name, rank, id: me.map(|m| m.id) }));
    }

    /// stable's replay export: the file in Replays/ and a notification (a click opens its folder), or the failure notice.
    fn export_replay(&self, p: &scores::Play, title: &str, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let o = self.opts.borrow();
        let mut n = self.notes.borrow_mut();
        match scores::export(self.inst, p, title) {
            Ok(path) => n.show(&o.l("ScoreManager_SavedReplayToFile").replace("{0}", &path.to_string_lossy()), [138, 43, 226], 6000.0, Some(format!("file:{}", path.display())), now, h),
            Err(_) => n.show_default(&o.l("ScoreManager_ReplayFailed"), now, h),
        }
    }

    /// osmium's Export button: the watched replay (`osr`) rendered to `Videos/<player> - <title>.mp4` by a separate `osmium --render`
    /// process (the options panel's Video export settings apply); `poll_renders` tells when it's done.
    fn start_render(&self, osr: &[u8], title: &str, player: &str, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let dir = self.inst.join("Videos");
        let stem: String = format!("{} - {title}", if player.trim().is_empty() { "Guest" } else { player }).chars().filter(|c| !"\\/:*?\"<>|".contains(*c) && !c.is_control()).collect();
        let out = (0..).map(|n| dir.join(if n == 0 { format!("{stem}.mp4") } else { format!("{stem} ({n}).mp4") })).find(|p| !p.exists()).unwrap_or_default();
        let tmp = std::env::temp_dir().join(format!("osmium-export-{}-{}.osr", std::process::id(), self.renders.borrow().len() + now as usize));
        let log = std::fs::create_dir_all(self.inst.join("Logs")).and_then(|_| std::fs::File::create(self.inst.join("Logs").join("render.log")));
        let child = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&tmp, osr)).and_then(|_| std::env::current_exe()).and_then(|exe| osm_assets::command(exe)
            .args(["--no-copy", "--render"]).arg(&tmp).arg(&out).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null())
            .stderr(log.map_or(std::process::Stdio::null(), std::process::Stdio::from)).spawn());
        let mut n = self.notes.borrow_mut();
        match child {
            Ok(c) => { self.renders.borrow_mut().push((c, out, tmp)); n.show("Rendering the replay to a video in the background...", [138, 43, 226], 4000.0, None, now, h) }
            Err(e) => { let _ = std::fs::remove_file(&tmp); n.show_default(&format!("Couldn't start the video export: {e}"), now, h) }
        }
    }

    /// Video exports that finished: a notification each (the video opens on a click), their temporary replay files removed.
    fn poll_renders(&self, h: f32) {
        let mut rs = self.renders.borrow_mut();
        if rs.is_empty() { return }
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        rs.retain_mut(|(c, out, tmp)| {
            let Ok(Some(st)) = c.try_wait() else { return true };
            let _ = std::fs::remove_file(&*tmp);
            let mut n = self.notes.borrow_mut();
            if st.success() { n.show(&format!("Video saved to {}", out.display()), [138, 43, 226], 6000.0, Some(format!("file:{}", out.display())), now, h) }
            else { n.show_default("The video export failed (see Logs/render.log).", now, h) }
            false
        });
    }

    /// A saved score's export (its replay file), like `export_replay`.
    fn export_saved(&self, osr: &Path, sc: &osm_db::Score, title: &str, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let o = self.opts.borrow();
        let mut n = self.notes.borrow_mut();
        match std::fs::read(osr).map_err(|_| ()).and_then(|b| scores::export_bytes(self.inst, &b, &sc.player, title, sc.timestamp_ticks, sc.mode).map_err(|_| ())) {
            Ok(path) => n.show(&o.l("ScoreManager_SavedReplayToFile").replace("{0}", &path.to_string_lossy()), [138, 43, 226], 6000.0, Some(format!("file:{}", path.display())), now, h),
            Err(_) => n.show_default(&o.l("ScoreManager_ReplayFailed"), now, h),
        }
    }

    /// The user panel was clicked (stable's `ShowLocalUserOptions`): signed out, the sign-in panel; signed in, the profile dialog
    /// (View Profile, Sign Out in the main menu, Change Avatar, Close).
    fn user_panel(&self, in_menu: bool) { let mut o = self.opts.borrow_mut(); self.user_panel_with(in_menu, &mut o) }

    /// `user_panel` with the options already borrowed.
    fn user_panel_with(&self, in_menu: bool, o: &mut Options) {
        use osm_render::dialog::*;
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        if !o.has_login() { return o.open_login(now) }
        let me = osm_render::bancho::ME.read().unwrap().as_ref().map_or(0, |m| m.id);
        let mut d = Dialog::new("").with_panel(me).opt(o.l("UserProfile_ViewProfile"), [58, 110, 165], Some("profile-view"));
        if in_menu { d = d.opt(o.l("UserProfile_SignOut"), [255, 165, 0], Some("profile-signout")) }
        d = d.opt(o.l("UserProfile_ChangeAvatar"), [255, 165, 0], Some("profile-avatar")).opt(o.l("General_Close"), [169, 169, 169], None);
        self.dialogs.borrow_mut().show(d);
    }

    /// A pick in the profile dialog.
    fn profile_pick(&self, pick: &str) {
        let id = osm_render::bancho::ME.read().unwrap().as_ref().map_or(0, |m| m.id);
        match pick {
            "profile-view" => open_url(&format!("{}/users/{id}", osm_render::bancho::web("osu"))),
            "profile-avatar" => open_url(&format!("{}/home/account/edit#avatar", osm_render::bancho::web("osu"))),
            // stable's PerformLogout, then the sign-in panel
            "profile-signout" => {
                self.online.borrow().net.send(online::Cmd::Logout);
                osm_render::bancho::update_me(|m| *m = None);
                let mut o = self.opts.borrow_mut();
                o.logout();
                o.set_login(options::Login::Form);
                if !o.is_open() { o.open_login(self.t0.elapsed().as_secs_f64() * 1000.0) }
            }
            _ => {}
        }
    }

    /// A result row / the beatmap dialog's Download: an own download in progress asks to cancel it; a map you have asks first; else queued.
    fn start_row_download(&self, win: &Window, map: osm_render::direct::OnlineMap, no_video: bool, confirmed: bool) {
        use osm_render::dialog::*;
        let (now, h) = (self.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        let exists = self.have_set(map.set_id);
        if self.row_dls.borrow().contains(&map.set_id) {
            if let Some(id) = self.downloads.borrow().id_of(map.set_id) { self.ask_abort(id) }
        } else if map.server_file.is_empty() { self.notice.borrow_mut().show("Can't download this file (please report this)", 2000.0, now, h) }
        else if exists && !confirmed {
            *self.redownload.borrow_mut() = Some((map, no_video));
            self.dialogs.borrow_mut().show(Dialog::new("You already have a copy of this beatmap!  Are you sure you want to download it again?")
                .opt("Yes, redownload this map!", YELLOW_GREEN, Some("dl-redownload")).opt("No, forget it.", ORANGE_RED, None));
        } else if !self.downloads.borrow_mut().add(map.set_id, &map.filename(), &map.title, no_video, if no_video { map.size_no_video } else { map.size }) {
            self.notice.borrow_mut().show("This beatmap is already being downloaded!", 2000.0, now, h)
        } else {
            self.row_dls.borrow_mut().insert(map.set_id);
            self.dl_events.borrow_mut().push((map.set_id, None));
            if self.dl_panel.borrow().responding() == Some(map.set_id) { self.dl_panel.borrow_mut().hide_response(now, true) }
        }
    }

    fn ask_abort(&self, id: u64) {
        use osm_render::dialog::*;
        self.dl_abort.set(Some(id));
        self.dialogs.borrow_mut().show(Dialog::new("Would you like to cancel the download?")
            .opt("Yes, cancel this download.", ORANGE_RED, Some("dl-abort")).opt("No, keep downloading.", YELLOW_GREEN, None));
    }

    fn watch_songs(&self, win: &Window, in_select: bool) {
        use osm_assets::import::Change;
        let songs = self.inst.join("Songs");
        for c in self.watch.poll() {
            let flagged = match c {
                Change::Root => !self.import_pending.replace(true),
                Change::Folder(d) => {
                    let Some(top) = d.strip_prefix(&songs).ok().and_then(|r| r.components().next()).map(|c| songs.join(c)) else { continue };
                    let now = self.t0.elapsed().as_secs_f64() * 1000.0;
                    self.watch_mute.borrow_mut().retain(|m| m.1 > now);
                    if self.watch_mute.borrow().iter().any(|m| m.0 == top) { continue }
                    let mut ch = self.changed.borrow_mut();
                    if ch.contains(&top) { false } else { ch.push(top); self.import_pending.set(true); true }
                }
            };
            if flagged && in_select {
                let s = self.opts.borrow().l("BeatmapManager_NewBeatmapDetected");
                self.notice.borrow_mut().show(&s, 2000.0, self.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
            }
        }
    }

    /// Files opened / dropped, all taken as the first one's type. Beatmap packages move into Songs/ and song
    /// select (re)opens to import them; the first skin that imports is selected and the options open at its section, in the menu.
    // shortcut: audio files (→ a new map in the editor) are ignored: no editor
    fn open_files(&self, win: &Window, files: &[PathBuf], screen: Screen) -> Goto { self.open_files_in(win, files, screen, None) }

    /// `open_files` with the library song select holds (`ctx.sets` is lent to it while it runs)
    fn open_files_in(&self, win: &Window, files: &[PathBuf], screen: Screen, lib: Option<&[Vec<osm_render::select::Diff>]>) -> Goto {
        use osm_assets::import::{self, Failure};
        let Some(first) = files.first() else { return Goto::Stay };
        let (now, h) = (self.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        let ext = first.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let mut failures = vec![];
        let to = match ext.as_str() {
            "osz" | "osz2" | "zip" => {
                let mut to = Goto::Select;
                for f in files {
                    match import::take_package(&self.inst.join("Songs"), f, ext == "osz2") {
                        Ok(()) => self.import_pending.set(true),
                        // a failed move ends it (a message box in stable)
                        Err(e) => { let stop = matches!(e, Failure::Move(_)); failures.push(e); if stop { to = Goto::Stay; break } }
                    }
                }
                // in Play (and Edit) only a centre box; song select is re-entered, any other screen goes to it
                if to == Goto::Select && screen == Screen::Play {
                    self.notice.borrow_mut().show("New beatmap available - visit song select to finish importing!", 1000.0, now, h);
                    to = Goto::Stay;
                }
                to
            }
            "osk" => {
                let mut to = Goto::Stay;
                for f in files {
                    match import::osk(&self.inst.join("Skins"), f) {
                        Ok(name) => {
                            let mut o = self.opts.borrow_mut();
                            o.refresh_skins();
                            o.cfg.set("Skin", name);
                            // (the screens' per-frame `reskin` loads it)
                            o.show_skin_section(now);
                            to = Goto::Menu;
                            break;
                        }
                        Err(e) => failures.push(e),
                    }
                }
                to
            }
            // stable's replay file: read and kept with the local scores, then its ranking (watched-replay view) over song select;
            // in Play only the centre notice (the score is kept all the same)
            "osr" => {
                let sc = scores::read_replay_file(first);
                let find = |l: &[Vec<osm_render::select::Diff>], md5: &str| l.iter().flatten().find(|d| d.md5 == md5).map(|d| (d.path.clone(), d.offsets.0 + d.offsets.1));
                let map = sc.as_ref().and_then(|s| match lib { Some(l) => find(l, &s.beatmap_md5), None => find(&self.sets.borrow(), &s.beatmap_md5) });
                match (&sc, &map) {
                    (None, _) => { let m = self.opts.borrow().l("ScoreManager_ReplayCorrupt"); self.notes.borrow_mut().show_default(&m, now, h) }
                    // osu!direct is asked for the missing map
                    (Some(s), None) => self.pickup_lookup(&s.beatmap_md5, now, h),
                    (Some(s), Some(_)) => if let Err(e) = scores::save_score(self.inst, s, &[]) { eprintln!("osmium: couldn't save the replay's score: {e}") },
                }
                if screen == Screen::Play { self.notice.borrow_mut().show("Replay has been loaded.", 1000.0, now, h); return Goto::Stay }
                match (sc, map) { (Some(s), Some((p, offs))) => { *self.open_replay.borrow_mut() = Some((p, s, offs)); Goto::Select } _ => Goto::Stay }
            }
            "mp3" | "ogg" => Goto::Stay,
            "png" | "jpg" | "jpeg" | "avi" | "flv" | "mp4" | "m4v" | "mpg" | "wmv" => { self.notes.borrow_mut().show_default(&self.opts.borrow().l("General_File_EnterEditor"), now, h); Goto::Stay }
            _ => {
                let p = first.to_string_lossy();
                if !p.starts_with('-') && p.contains('.') { self.notes.borrow_mut().show_default(&format!("{} ({p})", self.opts.borrow().l("General_File_UnknownType")), now, h) }
                Goto::Stay
            }
        };
        self.import_notices(win, failures);
        to
    }

    /// Player load: audio failure, the DisableMouseButtons reminder (once), music or master volume at 0.
    fn play_warnings(&self, win: &Window) {
        let (now, h) = (self.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        let o = self.opts.borrow();
        let mut n = self.notes.borrow_mut();
        if o.cfg.bool("MouseDisableButtons", false) && !self.warned_mouse.replace(true) {
            // the bound key's name (Keys.None when unbound)
            let key = Some(o.binds.key(DISABLE_MOUSE)).filter(|k| !k.is_empty()).unwrap_or("None");
            n.show(&o.l("InputManager_MouseButtonsDisabledWarning").replace("{0}", key), notification::BEIGE, 10000.0, None, now, h);
        }
        if osm_audio::VOLUME[osm_audio::MUSIC].load(Relaxed) == 0 || osm_audio::VOLUME[osm_audio::MASTER].load(Relaxed) == 0 {
            n.show(&o.l("Player_MusicVolumeWarning"), notification::RED, 5000.0, Some("restore-volume".into()), now, h);
        }
    }

    /// (stable's capped update rate, display refresh, "can run slowly"): the play's rate only while playing unpaused
    fn frame_rate(&self, win: &Window) -> (f64, f64, bool) {
        let o = self.opts.borrow();
        let refresh = win.refresh_rate();
        let play = self.mode.get() == volume::Mode::Play && !self.paused.get();
        let rate = osm_render::fps::update_rate(o.cfg.str("FrameSync"), o.cfg.str("CustomFrameLimit").and_then(|v| v.parse().ok()), play, refresh);
        // "can run slowly": minimized 15, unfocused 30, except while playing or watching (VSync is never capped)
        let watching = self.mode.get() == volume::Mode::Play && self.ripple_play.get().1;
        let slow = (win.minimized() || !win.focused()) && !self.playing.get() && !watching;
        (if slow && o.cfg.str("FrameSync") != Some("VSync") { rate.min(if win.minimized() { 15.0 } else { 30.0 }) } else { rate }, refresh, slow)
    }

    /// ms per frame for the limiter. shortcut: VSync paces at the refresh rate here (the port presents without vsync), upgrade with a swap interval
    fn frame_period(&self, win: &Window) -> f64 {
        let (rate, refresh, _) = self.frame_rate(win);
        1000.0 / if rate.is_finite() { rate } else if self.opts.borrow().cfg.str("FrameSync") == Some("VSync") { refresh } else { f64::INFINITY }
    }

    /// End of a screen's frame: sleep out the rest of the frame period.
    fn limit(&self, win: &Window) { let p = self.frame_period(win); self.limiter.borrow_mut().wait(self.t0, p) }

    /// The play's 1 ms input loop: whether a new frame is due (frames paced like `limit`, input polled in between).
    fn frame_due(&self, win: &Window, now: f64) -> bool { let p = self.frame_period(win); self.limiter.borrow_mut().due(now, p) }

    /// The play loop's poll sleep: 1 ms, cut short when the next frame is due sooner (a fixed 1 ms sleep capped play at ~800 fps).
    fn poll_sleep(&self, win: &Window) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let wait = self.limiter.borrow().until_due(now, self.frame_period(win)).clamp(0.0, 1.0);
        if wait > 0.0 { std::thread::sleep(Duration::from_secs_f64(wait / 1000.0)) }
    }

    /// An options panel button (by its lowercased label key); Key Bindings is handled in `volume`.
    fn options_button(&self, key: &str, win: &Window) {
        use osm_render::dialog::YELLOW_GREEN;
        let (now, h) = (self.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        match key {
            "options_openosufolder" => open_folder(self.inst),
            "options_openskinfolder" => {
                self.create_user_skin();
                if let Some(d) = skin_dir(self.inst, &self.opts.borrow().cfg) { open_folder(&d) }
            }
            "optionsskin_exportasosk" => self.export_skin(now, h),
            // stable re-runs itself elevated to grant every user full control of the folder and clear read-only flags
            // (and re-register the file associations), then reloads the screen
            "options_forcefolderpermissions" => {
                allow_user_writes(self.inst);
                let s = self.opts.borrow().l("Options_ForceFolderPermissions_Successful");
                self.notes.borrow_mut().show(&s, YELLOW_GREEN, 4000.0, None, now, h);
                self.reload.set(true);
            }
            "options_markmapsplayed" => self.lib(LibOp::MarkPlayed, h),
            // shortcut: opened from the menu and song select only (stable: from any mode, returning there)
            "options_audio_offsetwizard" => self.offset_wizard.set(matches!(self.screen.get(), Screen::Menu | Screen::Select)),
            // the dialog works on the user's skin: the default one becomes "User" first; the panel stays open under it
            "options_osumanialayout" => {
                self.create_user_skin();
                let mut o = self.opts.borrow_mut();
                let dir = skin_dir(self.inst, &o.cfg);
                self.mania_layout.borrow_mut().show(now, &mut o, dir, win.get_size());
            }
            // (no multiplayer match can be running here)
            "options_skinpreview" => {
                use osm_render::dialog::{Dialog, ORANGE_RED};
                let o = self.opts.borrow();
                self.dialogs.borrow_mut().show(Dialog::new("Preview your current skin in gameplay?").opt(o.l("General_Confirm"), YELLOW_GREEN, Some("skin-preview")).opt(o.l("General_Cancel"), ORANGE_RED, None));
            }
            "options_deleteallunrankedmaps" => self.lib(LibOp::AskDeleteUnranked, h),
            _ => {}
        }
    }

    /// `SkinManager.CreateUserSkin`: on the default skin, the skin becomes "User" (Skins/User, made if missing). The screens'
    /// per-frame `reskin` loads it (stable reloads the screen).
    fn create_user_skin(&self) {
        if skin_dir(self.inst, &self.opts.borrow().cfg).is_some() { return }
        if std::fs::create_dir_all(self.inst.join("Skins").join("User")).is_err() { return }
        osm_assets::forget_listings();
        let mut o = self.opts.borrow_mut();
        o.cfg.set("Skin", "User".into());
        o.refresh_skins();
    }

    /// `SkinManager.ExportSkin`: the current skin zipped to Exports/<skin.ini Name>.osk, then that folder opens.
    fn export_skin(&self, now: f64, h: f32) {
        use osm_render::dialog::YELLOW_GREEN;
        let o = self.opts.borrow();
        let mut n = self.notes.borrow_mut();
        let Some(dir) = skin_dir(self.inst, &o.cfg) else { return n.show_default(&o.l("OptionsSkin_CannotExportDefault"), now, h) };
        let name = format!("{}.osk", self.sprites().ini.get("General", "Name").unwrap_or("Unknown"));
        // Windows' invalid file name characters removed
        let file: String = name.chars().filter(|c| !"\"<>|:*?\\/".contains(*c) && !c.is_control()).collect();
        let exports = self.inst.join("Exports");
        match std::fs::create_dir_all(&exports).and_then(|_| osm_assets::import::zip_dir(&dir, &exports.join(&file))) {
            Ok(()) => { n.show(&format!("{name} has been exported.  Opening the Exports folder..."), YELLOW_GREEN, 6000.0, None, now, h); open_folder(&exports) }
            // port-only: stable's export has no error path of its own (the game's crash handler would catch it)
            Err(e) => n.show_default(&format!("Couldn't export the skin: {e}"), now, h),
        }
    }

    /// A Maintenance action on the library: run at once, or by song select when it holds the list.
    fn lib(&self, op: LibOp, h: f32) {
        let Ok(mut sets) = self.sets.try_borrow_mut() else { return self.lib_op.set(Some(op)) };
        self.run_lib_op(op, &mut sets, h);
    }

    /// `maintenanceMarkMapsPlayed` / `maintenanceDeleteAllUnranked` on `sets`.
    fn run_lib_op(&self, op: LibOp, sets: &mut Vec<Vec<osm_render::select::Diff>>, h: f32) {
        use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let o = self.opts.borrow();
        let user = o.cfg.str("Username").unwrap_or("").to_string();
        // unsubmitted / pending maps not by you, in folders with no ranked map and none by you
        let unranked = |s: &Vec<osm_render::select::Diff>| s.iter().any(|d| matches!(d.status, 1 | 2) && d.creator != user) && !s.iter().any(|d| d.status == 4 || d.creator == user);
        match op {
            LibOp::MarkPlayed => {
                for d in sets.iter_mut().flatten() { d.played = true }
                self.notes.borrow_mut().show(&o.l("Options_MarkMapsPlayed_Success"), YELLOW_GREEN, 4000.0, None, now, h);
                drop(o);
                self.save_db(sets);
                if self.screen.get() != Screen::Menu { self.reload.set(true) }
            }
            // `Player.StartAutoplay(true)`: not while playing (watching is fine) or during a transition; a random map of the play mode
            // (99 tries) that is there and has a length, played with Auto alone from its preview point, the options panel open
            LibOp::SkinPreview => {
                drop(o);
                let watching = self.ripple_play.get().1;
                if (self.screen.get() == Screen::Play && !watching) || self.fade.get().1 != Fade::Idle { return }
                let mode = last_play_mode(self);
                let all: Vec<&osm_render::select::Diff> = sets.iter().flatten().collect();
                let fits = |d: &osm_render::select::Diff| (d.mode == mode || d.mode == 0) && d.path.exists() && d.length_ms > 0.0;
                let mut pick = None;
                for _ in 1..if all.is_empty() { 0 } else { 100 } {
                    if pick.is_some_and(fits) { break }
                    pick = Some(all[rng().next_range(0, all.len() as i32) as usize]);
                }
                let Some(d) = pick.filter(|d| fits(d)) else {
                    return self.notes.borrow_mut().show_default("Failed to find a map to preview with! Please download more beatmaps!", now, h);
                };
                let preview = std::fs::read(&d.path).ok().map(|b| osm_beatmap::parse(&osm_beatmap::decode(&b)))
                    .and_then(|bm| bm.general.get("PreviewTime").and_then(|v| v.trim().parse().ok())).unwrap_or(-1);
                self.mods.set(osm_render::modselect::AUTO);
                self.replay_start.set(preview);
                *self.preview_play.borrow_mut() = Some(d.path.clone());
            }
            LibOp::AskDeleteUnranked => {
                let count: usize = sets.iter().filter(|s| unranked(s)).map(|s| s.iter().filter(|d| matches!(d.status, 1 | 2) && d.creator != user).count()).sum();
                let d = Dialog::new(o.l("Options_DeleteWarning").replace("{0}", &count.to_string())).opt(o.l("General_Confirm"), YELLOW_GREEN, Some("delete-unranked")).opt(o.l("General_Cancel"), ORANGE_RED, None);
                drop(o);
                self.dialogs.borrow_mut().show(d);
            }
            LibOp::DeleteUnranked => {
                drop(o);
                // (the running import has the watcher muted already)
                let importing = self.import_job.borrow().is_some();
                if !importing { self.watch.mute() }
                let mut deleted = self.db_deleted.borrow_mut();
                sets.retain(|s| {
                    let Some(dir) = s.first().and_then(|d| d.path.parent()).filter(|_| unranked(s)) else { return true };
                    // a folder the bin refuses stays (stable ignores the failure too)
                    let gone = osm_assets::trash::send(dir).inspect_err(|e| eprintln!("deleting {}: {e}", dir.display())).is_ok();
                    if gone { deleted.push(dir.to_path_buf()) }
                    !gone
                });
                drop(deleted);
                if !importing { self.watch.unmute() }
                self.save_db(sets);
                // the next song select processes the whole library again
                self.import_pending.set(true);
                self.full_import.set(true);
                self.library_gen.set(self.library_gen.get() + 1);
                if self.screen.get() != Screen::Menu { self.reload.set(true) }
            }
        }
    }

    /// Writes this session's library changes to osu!.db (see `save_db`); the deleted folders are dropped from it once written.
    /// An online leaderboard request goes out: `query` with the user's name and password hash, the reply comes back on `lb_chan`.
    fn send_scores_request(&self, token: u64, query: &str) {
        let (user, pw) = { let o = self.opts.borrow(); (o.cfg.str("Username").unwrap_or("").to_string(), o.password.clone().unwrap_or_default()) };
        let url = format!("{}{query}&us={}&ha={pw}", osm_render::bancho::web("osu"), osm_render::leaderboard::url_encode(&user));
        let tx = self.lb_chan.0.clone();
        std::thread::spawn(move || { let _ = tx.send(LbGot::Scores(token, http_get(&url).map(|b| String::from_utf8_lossy(&b).into_owned()))); });
    }

    /// After a leaderboard reply: "Scores could not be retrieved." (DarkRed, 100 ms a character) for a malformed one; the online-offset
    /// message (centre, 2000 ms).
    fn leaderboard_messages(&self, ok: bool, offset_msg: Option<String>, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        if !ok { let s = "Scores could not be retrieved."; self.notes.borrow_mut().show(s, [139, 0, 0], s.len() as f64 * 100.0, None, now, h) }
        if let Some(m) = offset_msg { self.notice.borrow_mut().show(&m, 2000.0, now, h) }
    }

    /// Outside song select (which takes them itself): the leaderboard request that is due goes out, replies are kept and their maps take
    /// what they say, avatars are kept. Returns the maps a reply came for.
    fn poll_leaderboards(&self, h: f32) -> Vec<PathBuf> {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let unix_now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let mut lb = self.leaderboards.borrow_mut();
        if let Some((token, query)) = lb.due(now) { self.send_scores_request(token, &query) }
        let mut got = vec![];
        for g in self.lb_chan.1.try_iter() {
            match g {
                LbGot::Scores(token, body) => if let Some((p, ok)) = lb.reply(token, body.as_deref(), unix_now) {
                    let mut msg = None;
                    if let Ok(mut sets) = self.sets.try_borrow_mut() {
                        for d in sets.iter_mut().flatten().filter(|d| d.path == p.path) { msg = osm_render::select::apply_reply(d, &lb.boards[&p.map]).or(msg) }
                    }
                    self.leaderboard_messages(ok, msg, h);
                    got.push(p.path);
                },
                LbGot::Avatar(id, img) => if let Some(i) = img { lb.avatars.insert(id, Some(Arc::new(i))); },
            }
        }
        got
    }

    /// stable's Player warning by the map's status (not on a retry): Qualified / Loved say no pp is awarded and the scores may go; an
    /// unknown or pending map that a leaderboard reply flagged as lazer-only says so. Also run when a reply for the map arrives in play.
    /// Returns the status it saw.
    fn status_warning(&self, map_path: &Path, now: f64, h: f32, show: bool) -> u8 {
        let status = self.sets.borrow().iter().flatten().find(|d| d.path == map_path).map_or(0, |d| d.status);
        let lazer_only = || {
            let md5 = std::fs::read(map_path).map(|b| osm_render::bancho::md5_hex(&b)).unwrap_or_default();
            self.leaderboards.borrow().boards.iter().any(|(k, b)| k.0 == md5 && b.lazer_only)
        };
        let key = match status { 6 => Some("Player_QualifiedWarning"), 7 => Some("Player_LovedWarning"), 0 | 2 if lazer_only() => Some("Player_LazerOnlyWarning"), _ => None };
        if let Some(key) = key.filter(|_| show) {
            let s = self.opts.borrow().l(key);
            self.notice.borrow_mut().show_kind(&s, 5000.0, now, h, osm_render::notice::Kind::Warning);
        }
        status
    }

    fn save_db(&self, sets: &[Vec<osm_render::select::Diff>]) {
        let mut deleted = self.db_deleted.borrow_mut();
        let player = self.opts.borrow().cfg.str("Username").unwrap_or("").to_string();
        match save_db(self.inst, sets, &deleted, &player) {
            Ok(()) => deleted.clear(),
            Err(e) => eprintln!("saving osu!.db: {e}"),
        }
    }

    /// A feature this port doesn't have yet (editor, multiplayer, sign-in, ...).
    /// port-only: a centre message for features the port lacks (1000 ms, stable's most common centre-message time)
    fn not_implemented(&self, h: f32) { self.notice.borrow_mut().show("Not implemented", 1000.0, self.t0.elapsed().as_secs_f64() * 1000.0, h) }

    /// The setup the cfg asks for now, after stable's change hooks: Fullscreen pulls Letterboxing along; turning Letterboxing off in
    /// fullscreen resets the fullscreen size to the desktop's.
    fn want_setup(&self, win: &Window, now: f64) -> Setup {
        let mut o = self.opts.borrow_mut();
        // Android: always fullscreen (an app has no window to shrink); the resolution and letterboxing options work as on a monitor, its
        // modes emulated (the game drawn at the chosen size and stretched over the screen, `Window::set_display`), which also lets a weak
        // GPU fill fewer pixels
        #[cfg(target_os = "android")]
        if !o.cfg.bool("Fullscreen", true) { o.cfg.set("Fullscreen", "1".into()) }
        let desktop = win.desktop_size();
        let fs = o.cfg.bool("Fullscreen", true);
        let (pfs, plb) = self.screen_cfg.get();
        if fs != pfs && o.cfg.bool("Letterboxing", fs) != fs { o.cfg.set("Letterboxing", if fs { "1" } else { "0" }.into()) }
        let lb = o.cfg.bool("Letterboxing", fs);
        if fs == pfs && lb != plb && fs && !lb { o.cfg.set("WidthFullscreen", desktop.0.to_string()); o.cfg.set("HeightFullscreen", desktop.1.to_string()) }
        self.screen_cfg.set((fs, lb));
        // the browser build: the game fills the page's canvas, which follows the browser window; Fullscreen only switches the page's fullscreen
        // shortcut: the resolution and letterboxing options do nothing there
        #[cfg(target_os = "wasi")]
        { let _ = now; return Setup { display: if fs { Display::Borderless } else { Display::Windowed(0, 0) }, game: (0, 0), at: (0, 0), letterbox: false } }
        #[allow(unreachable_code)]
        let (setup, failed) = screen_setup(&mut o.cfg, desktop, &self.modes, self.fixed_size);
        if failed { let s = o.l("GameBase_ResolutionChangeFailed"); drop(o); self.notes.borrow_mut().show_default(&s, now, win.get_size().1 as f32) }
        setup
    }

    /// Put the window and the game area in `s`.
    fn apply_setup(&self, win: &mut Window, s: Setup) {
        win.set_display(s.display);
        win.set_letterbox(s.letterbox.then_some((s.game, s.at)));
        self.display.set(Some(s));
        self.fullscreen.set(self.opts.borrow().cfg.bool("Fullscreen", true) && self.fixed_size.is_none());
    }

    fn present(&self, win: &mut Window, mut cv: osm_render::draw::Canvas) {
        // the browser build: the player fullscreening the browser (F11, or Esc out of the page's fullscreen) changes the Fullscreen option, like Alt+Enter
        #[cfg(target_os = "wasi")]
        if let Some(fs) = win.take_fullscreen_change() { self.opts.borrow_mut().cfg.set("Fullscreen", if fs { "1" } else { "0" }.into()) }
        self.poll_renders(win.get_size().1 as f32);
        let was_active = self.active.replace(win.focused());
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        // fullscreen losing focus (after the first second): exclusive fullscreen is left for the desktop, and with MinimiseOnAltTabFullscreen
        // the window minimises when staying would matter (GLES, a confined cursor, a game area smaller than the desktop); back in focus,
        // exclusive fullscreen comes back
        if let Some(d) = self.display.get().filter(|_| self.fullscreen.get()) {
            if was_active && !win.focused() && now > 1000.0 {
                // (not by going borderless: making a window fullscreen gives it the keyboard focus on X11, which took it back from
                // whatever the user switched to)
                if matches!(d.display, Display::Exclusive(..)) { win.leave_fullscreen(); self.away.set(true) }
                let c = &self.opts.borrow().cfg;
                let desktop = win.desktop_size();
                let client = if d.letterbox { desktop } else { (d.game.0 as u32, d.game.1 as u32) };
                let confined = c.str("ConfineMouse").map_or(c.bool("ConfineMouseToFullscreen", true), |m| m != "Never");
                if c.bool("MinimiseOnAltTabFullscreen", true) && (win.gles() || confined || client.0 < desktop.0 || client.1 < desktop.1) { win.minimize() }
            }
            if !was_active && win.focused() && self.away.replace(false) { win.set_display(d.display) }
        }
        win.force_flush = self.opts.borrow().cfg.bool("ForceFrameFlush", false);
        let h = win.get_size().1;
        if h > 0 && !win.minimized() { self.hires.set(use_hires(h, &self.opts.borrow().cfg, self.max_texture)) }
        self.frames.set(self.frames.get() + 1);
        // global binding: DisableMouseButtons, F10 by default
        let mut o = self.opts.borrow_mut();
        let c = &o.cfg;
        // ConfineMouse falls back to the legacy ConfineMouseToFullscreen (default on = Fullscreen)
        let confine = match c.str("ConfineMouse") { Some("Always") => true, Some("Never") => false, Some(_) => self.fullscreen.get(), None => c.bool("ConfineMouseToFullscreen", true) && self.fullscreen.get() };
        // watching in Play (replay / Auto): the OS pointer shows and raw input is off until the play ends. Exit:
        // input handling stops and the OS pointer shows (`Cursor.Show()`, next mode Exit); the screens fade the game cursor
        let exiting = !self.exit_at.get().is_nan();
        win.block_input(exiting);
        let play = self.mode.get() == volume::Mode::Play;
        let (idle, watching) = if play { self.ripple_play.get() } else { (false, false) };
        // the osu!Bancho users panel (the extended chat, F9): the OS pointer shows and the game cursor fades out (300 ms; back in over
        // 100), except while watching in Play, where stable keeps the game cursor too (`MouseManager.UpdateMouseCursorVisibility`)
        let extended = self.chat.borrow().extended();
        // stable's raw handler is inactive while the OS pointer's window cursor shows (the extended chat too): the OS pointer drives
        let raw = c.bool("RawInput", false) && !watching && !exiting && !extended;
        win.set_input(osm_render::window::Input { raw, sens: c.num("MouseSpeed", 1.0) as f32, abs_to_window: c.bool("AbsoluteToOsuWindow", raw), confine, os_cursor: watching || exiting || extended, tablet: c.bool("Tablet", false), alternate_touch: play && !self.paused.get() && !watching,
            touch_aim: play && !self.paused.get() && !watching && osm_render::extras::enabled() });
        let fade = |(shown, since, from): (bool, f64, f32)| from + (if shown { 1.0 } else { 0.0 } - from) * ((now - since) / if shown { 100.0 } else { 300.0 }).clamp(0.0, 1.0) as f32;
        let show_game = !extended || watching;
        if show_game != self.game_cursor.get().0 { self.game_cursor.set((show_game, now, fade(self.game_cursor.get()))) }
        let ga = fade(self.game_cursor.get());
        if ga < 1.0 {
            let from = cv.cursor.unwrap_or(cv.cmds.len());
            for cmd in &mut cv.cmds[from..] {
                match cmd { osm_render::draw::Cmd::Sprite { alpha, .. } | osm_render::draw::Cmd::Tris { alpha, .. } => *alpha *= ga, _ => {} }
            }
        }
        // stable's global keys (before any screen or overlay; not while a screen fades out)
        let global = !self.keybinds.borrow().active() && !self.mania_layout.borrow().active() && !self.fading_out();
        if global && win.is_xna_pressed(o.binds.key(DISABLE_MOUSE)) {
            let off = !o.cfg.bool("MouseDisableButtons", false);
            o.cfg.set("MouseDisableButtons", if off { "1" } else { "0" }.into());
            self.notice.borrow_mut().show(&format!("Mouse buttons are {}.", if off { "disabled" } else { "enabled" }), 1000.0, now, cv.h as f32);
        }
        // ToggleFrameLimiter: VSync / Power Saving → Optimal → Unlimited → Power Saving
        if global && win.is_xna_pressed(o.binds.key(FRAME_LIMITER)) {
            let refresh = win.refresh_rate();
            let (to, text) = match o.cfg.str("FrameSync") {
                Some("VSync" | "PowerSaving") => ("Optimal", format!("Optimal ({}fps)", (refresh * 8.0).min(960.0))),
                Some("Unlimited" | "Custom") => ("PowerSaving", format!("Power Saving ({}fps)", refresh * 2.0)),
                _ => ("Unlimited", o.l("Options_Graphics_FrameLimiter_UnlimGreen")),
            };
            o.cfg.set("FrameSync", to.into());
            let s = format!("{} {text}", o.l("Options_Graphics_FrameLimiter"));
            self.notice.borrow_mut().show(&s, 1000.0, now, cv.h as f32);
        }
        // Screenshot (Shift: upload): taken from this frame once it is drawn
        let shift = win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight);
        let shot = (global && win.is_xna_pressed(o.binds.key(SCREENSHOT))).then_some(shift);
        if global && win.is_xna_pressed(o.binds.key(BOSS_KEY)) && self.boss.get().is_none() {
            // an unpaused play (not watched) pauses, the master volume goes to 0 until the window is back
            if play && !self.paused.get() && !self.ripple_play.get().1 { self.boss_pause.set(true) }
            self.boss.set(Some((osm_audio::VOLUME[osm_audio::MASTER].load(Relaxed), false)));
            osm_audio::VOLUME[osm_audio::MASTER].store(0, Relaxed);
            // shortcut: minimizes instead of hiding to a tray icon (no first-use balloon either); restored by bringing the window back
            win.minimize();
        }
        // osmium-only test crash: Ctrl + the key left of 1 held for 7 s panics (the crash window, as for a real crash); a centre
        // countdown shows from 2 s in, and letting go clears it
        let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
        match (global && ctrl && win.is_key_down(Key::Backquote) && osm_render::extras::enabled(), self.crash_hold.get()) {
            (false, Some((_, shown))) => { self.crash_hold.set(None); if shown > 0 { self.notice.borrow_mut().clear(now) } }
            (true, None) => self.crash_hold.set(Some((now, 0))),
            (true, Some((t, shown))) => {
                let held = now - t;
                if held >= 7000.0 { panic!("test crash: Ctrl + ` was held for 7 seconds") }
                let left = 7 - (held / 1000.0) as i32;
                if held >= 2000.0 && left != shown {
                    self.notice.borrow_mut().show(&format!("osmium! will crash in {left}..."), 1100.0, now, cv.h as f32);
                    self.crash_hold.set(Some((t, left)));
                }
            }
            _ => {}
        }
        if let Some((v, away)) = self.boss.get() {
            let back = win.focused() && !win.minimized();
            if away && back { osm_audio::VOLUME[osm_audio::MASTER].store(v, Relaxed); self.boss.set(None) } else if !back { self.boss.set(Some((v, true))) }
        }
        // cursor ripples: one per new press of the drawn cursor since the last frame, on the game clock.
        // Off in Play with Cinema or while the Player's cursor is idle.
        let on = o.cfg.bool("CursorRipple", false) && !(play && (idle || self.mods.get() & osm_render::modselect::CINEMA != 0));
        if let Some((t, presses)) = cv.presses.take() {
            // a clock that jumped (another screen, a pause's live cursor, a seek) spawns nothing this frame
            if let Some(p) = self.ripple_clock.replace(Some(t)).filter(|&p| on && (0..=250).contains(&(t - p))) {
                self.ripples.borrow_mut().extend(presses.into_iter().filter(|x| x.0 > p).map(|x| (now, x.1)));
            }
        }
        let mut rs = self.ripples.borrow_mut();
        rs.retain(|r| now - r.0 < 700.0);
        if !rs.is_empty() {
            // GameBase layer: over the screen, under the overlays drawn below, and under the
            // cursor, except while watching in Play, where the cursor layers come first
            let cursor = if play && watching { vec![] } else { cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len())) };
            osm_render::skinned::draw_ripples(&mut cv, &self.sprites(), &rs, now);
            cv.cursor = Some(cv.cmds.len());
            cv.cmds.extend(cursor);
        }
        drop(rs);
        // watching in Play (replay / Auto): stable draws the trail and cursor right after the screen, under every overlay below
        if play && watching { cv.cursor = None }
        o.draw(&mut cv, now);
        {
            let cursor = cv.cursor.map(|c| cv.cmds.split_off(c));
            self.dl_panel.borrow_mut().draw(&mut cv, now, self.playing.get());
            // the chat (stable draws it after osu!direct and the overlay layer, before the dialogs)
            if !osm_render::bancho::offline() { self.chat.borrow_mut().draw(&mut cv, now, &o.cfg) }
            if let Some(c) = cursor { cv.cursor = Some(cv.cmds.len()); cv.cmds.extend(c) }
        }
        self.keybinds.borrow_mut().draw(&mut cv, now, &o);
        self.mania_layout.borrow_mut().draw(&mut cv, now);
        self.mod_select.borrow_mut().draw(&mut cv, now, o.strings(), self.mods.get());
        drop(o);
        self.collections.borrow_mut().draw(&mut cv, now);
        self.account.borrow_mut().draw(&mut cv, now);
        self.dialogs.borrow_mut().draw(&mut cv, now, &mut |cv, id, a| self.chat.borrow_mut().draw_profile_panel(cv, id, now, a));
        {
            // the channel list is a dialog: over everything, under the cursor
            let cursor = cv.cursor.map(|c| cv.cmds.split_off(c));
            self.chat.borrow_mut().draw_modal(&mut cv, now);
            if let Some(c) = cursor { cv.cursor = Some(cv.cmds.len()); cv.cmds.extend(c) }
        }
        // the volume control is under the notifications, the FPS counter and the status box
        self.vol.borrow_mut().draw(&mut cv, now);
        self.notes.borrow_mut().draw(&mut cv, now);
        self.notice.borrow_mut().draw(&mut cv, now);
        // drawn right after the notice overlay
        {
            let (rate, refresh, slow) = self.frame_rate(win);
            let mut fps = self.fps.borrow_mut();
            fps.frame(now, rate, refresh, slow, self.opts.borrow().cfg.bool("FpsCounter", false));
            // the chat's bottom buttons and its scrollbar push it up / left
            fps.set_offsets(self.chat.borrow().fps_offsets(), now);
            fps.draw(&mut cv, now);
        }
        // its layer fades in only while input is handled and no play runs (the intro and the exit fade it out)
        self.online.borrow_mut().draw(&mut cv, now, play && self.playing.get(), self.no_input.get() || exiting);
        // after the cursor
        self.tip.borrow_mut().draw(&mut cv, now, win.get_mouse_pos());
        // transition overlay: per 60 fps frame, out +10 up to 100 (then the screen changes), in −4 down to 0;
        // drawn black at alpha level/100 over everything
        let (mut v, mut st, last) = self.fade.get();
        // a screen setup change (Fullscreen, Letterboxing, the resolution) is deferred: `ChangeMode(current mode)` fades out, the
        // resize runs at the switch, then the screen fades back in. Here the screen is kept instead of re-created. During a screen's own
        // fade-out the resize waits for its end. A letterbox position change alone moves the game at once.
        let want = self.want_setup(win, now);
        if let Some(a) = self.display.get().filter(|a| a.display == want.display && a.game == want.game && a.at != want.at) {
            let _ = a;
            win.set_letterbox(want.letterbox.then_some((want.game, want.at)));
            self.display.set(Some(want));
        }
        let changed = self.display.get() != Some(want);
        if changed && matches!(st, Fade::Idle | Fade::In) { st = Fade::Out; self.leaving_play.set(false); self.resizing.set(true) }
        let f = if last.is_nan() { 0.0 } else { (now - last).clamp(0.0, 100.0) / (1000.0 / 60.0) };
        // music level: fading out −5 per *update* down to 10 (leaving gameplay −1 per update while over 50, not scaled by frame
        // time); fading in / idle +2 per 60 fps tick up to 100. Update rate with the default "Optimal"
        // limiter: min(960, 8·refresh) in play, max(that / 4, 2·refresh) elsewhere, i.e.
        // 480 / 120 per second at 60 Hz. shortcut: assumes a 60 Hz display and the Optimal limiter; upgrade by reading the monitor rate.
        let k = self.music_k.get();
        self.music_k.set(match st {
            Fade::Out if self.leaving_play.get() => if k > 50.0 { (k - 8.0 * f).max(50.0) } else { k },
            Fade::Out => (k - 5.0 * 2.0 * f).max(10.0),
            Fade::In | Fade::Idle if k < self.music_cap.get() => (k + 2.0 * f).min(100.0),
            Fade::In | Fade::Idle => k,
            Fade::Done => k,
        });
        match st {
            Fade::In => { v = (v - 4.0 * f).max(-1.0); if v <= 0.0 { st = Fade::Idle } }
            // Exit: 0.6 with the farewell voice (MenuVoice), 5 without
            Fade::Out => { v = (v + if self.exiting.get() { if self.opts.borrow().cfg.bool("MenuVoice", true) { 0.6 } else { 5.0 } } else { 10.0 } * f).min(100.0); if v >= 100.0 { st = Fade::Done } }
            _ => {}
        }
        if self.exiting.get() {
            // stable keeps the music fade as a whole number
            self.music_k.set((100.0 * (1.0 - v.clamp(0.0, 100.0) / 100.0).powi(3)).floor());
            win.set_opacity((3.0 - 3.0 * v / 100.0).min(1.0));
        }
        // (not while quitting: the window would change just before it closes)
        if st == Fade::Done && changed && !self.exiting.get() { self.apply_setup(win, want) }
        if st == Fade::Done && self.resizing.replace(false) { (v, st) = (140.0, Fade::In) }
        self.fade.set((v, st, now));
        if v > 0.0 { cv.rect(0.0, 0.0, cv.w as f32, cv.h as f32, [0.0; 3], (v.min(100.0) / 100.0) as f32, false) }
        // with Shaders, a fade in progress also blurs the frame (the bloom renderer at 0.004, alpha = the level, also left in the shared
        // alpha); it takes over the renderer's settings for that frame, unless a running Player decided after it (`player_bloom`)
        let (shaders, softening) = { let o = self.opts.borrow(); (o.cfg.bool("Shaders", false), o.cfg.bool("BloomSoftening", false)) };
        // BloomSoftening (with Shaders): every frame goes through the bloom shader at 0.004, alpha 0.15, before the frame's own passes,
        // which read the same unsoftened frame
        let soft = || osm_render::draw::Cmd::Bloom { mag: 0.004, alpha: 0.15, redtint: 0.0, additive: false };
        if shaders && softening { cv.cmds.push(soft()) }
        if (st != Fade::Idle || v > 0.0) && shaders && !self.player_bloom.get() {
            cv.cmds.retain(|c| !matches!(c, osm_render::draw::Cmd::Bloom { .. }));
            if softening { cv.cmds.push(soft()) }
            self.bloom.take();
            let alpha = (v.clamp(0.0, 100.0) / 100.0) as f32;
            BLOOM_ALPHA.store(alpha.to_bits(), Relaxed);
            cv.cmds.push(osm_render::draw::Cmd::Bloom { mag: 0.004, alpha, redtint: 0.0, additive: false });
        }
        if let Some((mag, alpha)) = self.bloom.take() { cv.cmds.push(osm_render::draw::Cmd::Bloom { mag, alpha, redtint: 0.0, additive: true }) }
        let pre = self.t0.elapsed().as_secs_f64() * 1000.0;
        // stable swaps without waiting for the display unless FrameSync is VSync, so its frames show at once (and tear)
        #[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
        { win.tearing = self.opts.borrow().cfg.str("FrameSync") != Some("VSync"); }
        let cmds = cv.cmds.len();
        match shot {
            Some(upload) => { let rgb = win.present_captured(&cv); self.save_screenshot(&rgb, cv.w, cv.h, upload, now) }
            None => win.present(cv),
        }
        // OSM_FRAME_STATS=1: every 2 s, the average frame time split into the screen's own work (and the limiter's sleep), the overlays
        // added here, the GL submit and the swap. The Wii U has no environment: a `frame-stats.txt` in its app folder turns them on, and
        // they are added to that file.
        static STATS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let stats_file = || osm_assets::local::app_dir().join("frame-stats.txt");
        let say = |line: String| if cfg!(target_os = "cafe") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(stats_file()) { let _ = writeln!(f, "{line}"); }
        } else { eprintln!("{line}") };
        if *STATS.get_or_init(|| std::env::var_os("OSM_FRAME_STATS").is_some() || cfg!(target_os = "cafe") && stats_file().is_file()) {
            // frames, window start, last frame's end, then sums: screen, overlays, GL submit, swap, draw commands
            thread_local! { static SUMS: std::cell::Cell<[f64; 8]> = const { std::cell::Cell::new([0.0; 8]) } }
            let end = self.t0.elapsed().as_secs_f64() * 1000.0;
            let mut p = SUMS.get();
            if p[2] > 0.0 { p[3] += now - p[2] }
            (p[0], p[2], p[4], p[5], p[6], p[7]) = (p[0] + 1.0, end, p[4] + pre - now, p[5] + win.prof.0, p[6] + win.prof.1, p[7] + cmds as f64);
            #[cfg(target_os = "linux")]
            { win.track_frames = true; }
            if end - p[1] >= 2000.0 {
                let n = p[0];
                // Wayland: the frames that reached the screen, their swap → screen delay, and how they were shown
                #[cfg(target_os = "linux")]
                if let Some(s) = win.presented().filter(|s| s.frames > 0) {
                    let per_s = 1000.0 / (end - p[1]);
                    say(format!("  shown {:.0} of {:.0} frames/s | swap → screen {:.2} ms avg, {:.2} worst | at a vblank {:.0}/s, scanned out directly {:.0}/s", s.frames as f64 * per_s, (s.frames + s.dropped) as f64 * per_s, s.delay / s.frames as f64, s.worst, s.vsync as f64 * per_s, s.direct as f64 * per_s));
                }
                say(format!("{:?} {:.3} ms/frame ({:.0} fps) | screen {:.3} overlays {:.3} gl {:.3} swap {:.3} | {:.0} cmds", self.screen.get(), (end - p[1]) / n, n * 1000.0 / (end - p[1]), p[3] / n, p[4] / n, p[5] / n, p[6] / n, p[7] / n));
                p = [0.0, end, end, 0.0, 0.0, 0.0, 0.0, 0.0];
            }
            SUMS.set(p);
        }
        self.background_save(win, now);
    }

    /// stable's background save (`DataStoreUpdater`, checked every second): after 10 screen changes (2 when the game may run slowly:
    /// minimized or unfocused, not playing) and either 10 minutes since the last save or a minute without input, outside play and the
    /// import, the settings and osu!.db are written (scores and collections are written as they change).
    /// Song select holds the library (`Ctx::sets` is lent to it): the save is left `due` for it to run with its copy (`save_due`).
    fn background_save(&self, win: &Window, now: f64) {
        let mut b = self.bg_save.get();
        if self.screen.get() != b.screen { b.changes += 1; b.screen = self.screen.get() }
        let mouse = win.get_mouse_pos();
        if mouse != b.mouse || win.mouse_buttons() != 0 || win.first_xna_pressed().is_some() || !win.edits().is_empty() { (b.input, b.mouse) = (now, mouse) }
        if b.last.is_nan() { (b.last, b.check) = (now, now) }
        if now - b.check >= 1000.0 {
            b.check = now;
            let slow = (win.minimized() || !win.focused()) && !self.playing.get();
            let busy = matches!(self.screen.get(), Screen::Play | Screen::Import) || self.exiting.get();
            if (now - b.last >= 600000.0 || now - b.input >= 60000.0) && b.changes >= if slow { 2 } else { 10 } && !busy {
                match self.sets.try_borrow() {
                    Ok(sets) => { self.save_all(&sets); (b.last, b.changes) = (now, 0) }
                    Err(_) => b.due = true,
                }
            }
        }
        self.bg_save.set(b);
    }

    /// A background save left for song select: run it with song select's library.
    fn save_due(&self, lib: &[Vec<osm_render::select::Diff>]) {
        let mut b = self.bg_save.get();
        if !std::mem::take(&mut b.due) { return }
        self.save_all(lib);
        (b.last, b.changes) = (self.t0.elapsed().as_secs_f64() * 1000.0, 0);
        self.bg_save.set(b);
    }

    /// The background save's writes: osu!.db from `lib`, then the settings.
    fn save_all(&self, lib: &[Vec<osm_render::select::Diff>]) {
        self.save_db(lib);
        if let Err(e) = self.opts.borrow_mut().save() { eprintln!("saving the cfg: {e}") }
    }

    /// The shutter, then `Screenshots/screenshotNNN.<format>`, a notification (clicking it opens the folder) and cfg `ScreenshotId`.
    /// Uploading (Shift) needs a login: it only says so, after writing the .jpg copy a PNG upload sends.
    fn save_screenshot(&self, rgb: &[u8], w: usize, h: usize, upload: bool, now: f64) {
        let (n, pan) = self.ui_voice("!shutter");
        if let Some(s) = self.bank.named(n) { self.ui_sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan }]) }
        let mut o = self.opts.borrow_mut();
        let format = match o.cfg.str("ScreenshotFormat").map(str::to_lowercase).as_deref() { Some("png") => "Png", Some("bmp") => "Bmp", _ => "Jpg" };
        let last = o.cfg.str("ScreenshotId").and_then(|v| v.parse().ok()).unwrap_or(0);
        let dir = self.inst.join("Screenshots");
        let saved = (|| {
            let (path, id) = osm_render::screenshot::next_path(&dir, last, format);
            let data = osm_render::screenshot::encode(rgb, w, h, format == "Jpg")?;
            // the browser build downloads it instead (user request; numbered from ScreenshotId all the same, nothing kept in OPFS)
            #[cfg(target_os = "wasi")]
            osm_render::web::download(&path.file_name()?.to_string_lossy(), &data);
            #[cfg(not(target_os = "wasi"))]
            {
                std::fs::create_dir_all(&dir).ok()?;
                std::fs::write(&path, data).ok()?;
                if upload && format != "Jpg" { std::fs::write(path.with_extension("jpg"), osm_render::screenshot::encode(rgb, w, h, true)?).ok()?; }
            }
            if upload { self.notes.borrow_mut().show_default(&o.l("Screenshot_LoginRequired"), now, h as f32) }
            Some((path, id))
        })();
        let mut notes = self.notes.borrow_mut();
        match saved {
            Some((path, id)) => {
                o.cfg.set("ScreenshotId", id.to_string());
                // (browser: downloaded, there's no folder to open)
                #[cfg(target_os = "wasi")]
                notes.show(&format!("Downloaded screenshot {}", path.file_name().unwrap_or_default().to_string_lossy()), [138, 43, 226], 6000.0, None, now, h as f32);
                #[cfg(not(target_os = "wasi"))]
                { let p = path.display().to_string(); notes.show(&format!("Saved screenshot to {p}"), [138, 43, 226], 6000.0, Some(format!("file:{p}")), now, h as f32) }
            }
            None => notes.show("Screnshot capture failed!", [255, 0, 0], 3000.0, None, now, h as f32),
        }
    }
}

fn alt_held(win: &Window) -> bool { win.is_key_down(Key::AltLeft) || win.is_key_down(Key::AltRight) }

/// Startup volumes from the install's cfg files, as stable loads them. (saved back on exit with the rest of the cfg)
fn load_volumes(cfg: &options::Cfg) {
    for (k, i) in [("VolumeUniversal", osm_audio::MASTER), ("VolumeEffect", osm_audio::EFFECT), ("VolumeMusic", osm_audio::MUSIC)] {
        if let Some(v) = cfg.str(k).and_then(|v| v.parse::<i32>().ok()) { osm_audio::VOLUME[i].store(v.clamp(0, 100), Relaxed) }
    }
}

/// The browser build fell back to WebGL and hasn't said so yet (shown after the menu's welcome sequence).
#[cfg(target_os = "wasi")]
static WEBGL_NOTICE: AtomicBool = AtomicBool::new(false);

/// The bancho connection as the game shows it: its thread, the status box and connection icon, the status last sent (and whether
/// song select sent it), the mouse last frame (activity).
struct OnlineUi { net: online::Online, overlay: osm_render::online_overlay::OnlineOverlay, sent: Option<(osm_render::bancho::Status, bool)>, mouse: (f32, f32),
    /// signed in with a connection (stable's `BanchoClient.Connected`)
    connected: bool }

impl OnlineUi {
    fn draw(&mut self, cv: &mut osm_render::draw::Canvas, now: f64, playing: bool, no_input: bool) { self.overlay.draw(cv, now, playing, no_input) }
}

pub fn main() {
    // the Wii U: https through rustls's pure-Rust crypto, and the game on a big stack (the main thread's is small)
    #[cfg(target_os = "cafe")]
    { osm_render::cafe::init_tls(); osm_render::cafe::with_stack(32 << 20, game_main); osm_render::cafe::exit(0) }
    #[allow(unreachable_code)]
    game_main()
}

fn game_main() {
    // a GUI program on Windows (no console window when double-clicked); run from CMD, it writes to that console
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" { fn AttachConsole(pid: u32) -> i32; }
        // ATTACH_PARENT_PROCESS
        unsafe { AttachConsole(u32::MAX) };
    }
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    // Android has no command line: OSMIUM_ARGS stands in (tab-separated)
    #[cfg(target_os = "android")]
    if let Some(v) = osm_assets::env_var("OSMIUM_ARGS") { a = v.split('\t').map(String::from).collect() }
    if a.first().is_some_and(|f| f == "--crash") { crash_window(Path::new(a.get(1).map_or("", String::as_str))) }
    crash_window_on_panic();
    let raw = a.clone();
    let mut flag = |f: &str| { let had = a.iter().any(|x| x == f); a.retain(|x| x != f); had };
    let (no_copy, regen) = (flag("--no-copy"), flag("--regen"));
    // the bancho server: stable's `-devserver <domain>` (either dash count), else OSMIUM_SERVER; never the official one
    let server = match a.iter().position(|x| x == "-devserver" || x == "--devserver") {
        Some(i) => { let v = a.get(i + 1).cloned(); a.drain(i..(i + 2).min(a.len())); Some(v.unwrap_or_default()) }
        None => osm_assets::env_var("OSMIUM_SERVER"),
    };
    if let Some(raw) = server { match osm_render::bancho::parse_server(&raw) { Ok(d) => osm_render::bancho::set_server(d), Err(e) => fatal(&e) } }
    // the beatmap mirror osu!direct uses instead of the bancho server: `--mirror <url>`, else OSMIUM_MIRROR
    let mirror = match a.iter().position(|x| x == "--mirror" || x == "-mirror") {
        Some(i) => { let v = a.get(i + 1).cloned(); a.drain(i..(i + 2).min(a.len())); Some(v.unwrap_or_default()) }
        None => osm_assets::env_var("OSMIUM_MIRROR"),
    };
    if let Some(raw) = mirror { match osm_render::direct::parse_mirror(&raw) { Ok(m) => osm_render::direct::set_mirror(m), Err(e) => fatal(&e) } }
    if regen { osm_assets::local::regenerate() }
    if a.first().is_some_and(|f| ["--frame", "--skinned", "--menu", "--video"].contains(&f.as_str())) { return view::run(&a) }
    // (the Wii U runs from its app folder on the SD card; with OSMIUM_DATA it runs in place too)
    let own_data = osm_assets::env_var("OSMIUM_DATA").is_none();
    if !no_copy && own_data && !cfg!(target_os = "cafe") {
        match copy_to_default() {
            Ok(Some(copy)) => relaunch(&copy, &raw),
            Ok(None) => {}
            Err(e) => eprintln!("osmium: couldn't copy itself to the default folder ({e}); running from here"),
        }
    }
    // the data folder (Songs, Skins, cfg, dbs): `OSMIUM_DATA` when set (e.g. a stable install), else osmium's own. The osu! install the
    // game files come from is separate (`OSU_PATH`, `osm_assets::local`).
    let inst = match osm_assets::env_var("OSMIUM_DATA").map(PathBuf::from).map_or_else(default_dir, Ok).and_then(data_folder) {
        Ok(d) => d,
        Err(e) => fatal(&format!("can't create the data folder: {e}\nusage: [OSU_PATH=<osu! install>] [OSMIUM_DATA=<data folder>] [OSMIUM_SERVER=<domain>] osmium [--no-copy] [--regen] [--devserver <domain>] [map.osu | file] [w h]")),
    };
    let inst = inst.as_path();
    if let Err(e) = osm_assets::local::prepare() { fatal(e) }
    if a.first().is_some_and(|f| f == "--render") { return export::run(&a[1..], inst) }
    osm_render::skinned::use_game_clock();
    let map = a.first().filter(|s| s.ends_with(".osu")).cloned();
    // any other file goes through the open-file handler, as a drop on the menu (stable: on the start-up argument, its mode replaces the intro)
    let open = a.first().filter(|s| !s.ends_with(".osu") && s.parse::<usize>().is_err()).map(PathBuf::from);
    let nums: Vec<usize> = a.iter().filter_map(|s| s.parse().ok()).collect();
    // packed skins in Skins/, before the cfg's skin is looked up (beatmaps: stable's import flag starts set, so the first song select imports)
    let mut import_failures = Vec::new();
    // (osmium's own: stable only imports a .osk that is opened / dropped)
    if osm_render::extras::enabled() { osm_assets::import::skins(&inst.join("Skins"), &mut import_failures); }
    // the built-in resources live as long as the program (threads, e.g. the gameplay sprite loader, look things up in them)
    let res: &'static [Resources] = Box::leak(osm_assets::builtin().into_boxed_slice());
    let builtin: &'static [&'static Resources] = Box::leak(res.iter().collect::<Vec<_>>().into_boxed_slice());
    let mods: i32 = std::env::var("OSM_MODS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let cfg = options::Cfg::load(inst);
    // a screen brightness a killed game left raised goes back (osmium's hit object brightness)
    osm_render::brightness::init(inst.join("Data").join("brightness-restore"));
    let skin_dir = skin_dir(inst, &cfg);
    let sample_dir = skin_dir.clone().filter(|_| cfg.bool("SkinSamples", true));
    // the screen setup comes from the cfg (`screen_setup`, applied once the window is up) unless a size is given on the command line;
    // the window opens borderless over the monitor when the game will fill it (fullscreen or letterboxed), else at the cfg's size
    let fixed_size = (nums.len() >= 2).then(|| (nums[0], nums[1]));
    let cfg_size = |k: &str| cfg.str(k).and_then(|v| v.parse::<usize>().ok()).filter(|&v| v < 9999);
    let fullscreen = fixed_size.is_none() && (cfg.bool("Fullscreen", true) || cfg.bool("Letterboxing", cfg.bool("Fullscreen", true)));
    let (w, h) = fixed_size.unwrap_or((cfg_size("Width").unwrap_or(1280), cfg_size("Height").unwrap_or(720)));
    // the window first: the sprite resolution depends on its height. CompatibilityContext asks for GLES (stable's ANGLE)
    #[cfg_attr(any(target_os = "wasi", target_os = "cafe"), allow(unused_mut))]
    let mut win = match Window::new("osu!", w, h, fullscreen, cfg.bool("CompatibilityContext", false), hdr_output(&cfg), builtin) { Ok(w) => w, Err(e) => fatal(&format!("can't open the game window: {e}")) };
    if hdr_output(&cfg) { eprintln!("osmium: HDR output {}", if win.hdr() { "on (scRGB)" } else { "unavailable here (SDR)" }) }
    // Threading mode (as in lazer). Multi-threaded: this thread keeps the window's events (input), the game runs on the update
    // thread and GL on the draw thread. Single-threaded: all of it here.
    #[cfg(not(target_os = "wasi"))]
    let threaded = multi_threaded(&cfg);
    // the game, from its start-up to its exit
    let run = move |mut win: Window| {
    let modes = win.video_modes();
    let max_texture = win.max_texture_size();
    let hires = use_hires(if fullscreen { win.monitor_height().unwrap_or(h) } else { h }, &cfg, max_texture);
    let skin = SkinLookup { beatmap_dir: None, skin_dir: skin_dir.clone(), builtin, hires };
    let vol = Volume::new(&skin, builtin);
    let opts = Options::new(inst, &skin, builtin);
    // the browser build: Fullscreen is whether the browser is fullscreen (the game never goes fullscreen by itself at start)
    #[cfg(target_os = "wasi")]
    let opts = { let mut o = opts; o.cfg.set("Fullscreen", if win.page_fullscreen() { "1" } else { "0" }.into()); o };
    let (cfg_fs, cfg_compat) = (opts.cfg.bool("Fullscreen", true), opts.cfg.bool("CompatibilityContext", false));
    let cfg_lb = opts.cfg.bool("Letterboxing", cfg_fs);
    let (cfg_threaded, cfg_hdr) = (multi_threaded(&opts.cfg), hdr_output(&opts.cfg));
    osm_render::hud_layout::set_enabled(opts.cfg.bool("LazerSkinLayout", true));
    let (perf_scan, perf_rx) = start_perf_scan(opts.cfg.bool("DetectPerformanceIssues", true));
    // the audio output (AudioDevice, AudioCompatibility) before the first engine starts
    osm_audio::set_output(opts.cfg.str("AudioDevice").unwrap_or(""), opts.cfg.bool("AudioCompatibility", false));
    let opts_sort = opts.cfg.str("TreeSortMode2").unwrap_or("Title").to_string();
    load_volumes(&opts.cfg);
    let chat = osm_render::chat::Chat::new(&skin, builtin, opts.strings().clone(), &opts.cfg, inst);
    let ctx = Ctx { inst, builtin, skin_name: RefCell::new(opts.cfg.str("Skin").unwrap_or_default().to_owned()), sprites: RefCell::new(Arc::new(osm_render::skinned::Sprites::load(&skin).expect("default sprites"))), skin_dir: RefCell::new(skin_dir), bank: osm_audio::Bank::new(None, sample_dir.as_deref(), builtin), sample_dir: RefCell::new(sample_dir), mods: std::cell::Cell::new(mods), vol: RefCell::new(vol), t0: Instant::now(), notice: RefCell::new(osm_render::notice::Notice::new(builtin)), fps: RefCell::new(osm_render::fps::Fps::new(&skin)), mode: std::cell::Cell::new(volume::Mode::Menu), limiter: Default::default(), paused: Default::default(), ui_sfx: osm_audio::Engine::start(None, 0.0), tip: RefCell::new(osm_render::tooltip::Tooltip::new(builtin)), notes: RefCell::new(Notifications::new(&skin, builtin)), warned_mouse: Default::default(), warned_interface: Default::default(), raw_cfg: std::cell::Cell::new((false, 1.0)), opts_took: Default::default(), fullscreen: std::cell::Cell::new(opts.cfg.bool("Fullscreen", true)), resizing: Default::default(), hires: std::cell::Cell::new(hires), hires_applied: std::cell::Cell::new(hires), max_texture, player_bloom: Default::default(), opts: RefCell::new(opts),
        dialogs: RefCell::new(osm_render::dialog::Dialogs::new(&skin, builtin)), keybinds: RefCell::new(osm_render::keybinds::KeyBindings::new(&skin, builtin)), collections: RefCell::new(osm_render::collections::CollectionDialog::new(&skin, builtin)), account: RefCell::new(osm_render::account::AccountDialog::new(&skin, builtin)), account_replies: mpsc::channel(), last_username: osu_db_player(inst), mania_layout: RefCell::new(osm_render::mania_layout::ManiaLayout::new(&skin, builtin)), force_reskin: Default::default(), skin_load: Default::default(), mod_select: RefCell::new(osm_render::modselect::ModSelect::new(&skin, builtin)), dialog_pick: Default::default(), dialog_buttons: Default::default(), fade: std::cell::Cell::new((0.0, Fade::Idle, f64::NAN)), music_k: std::cell::Cell::new(100.0), leaving_play: Default::default(), exiting: Default::default(), exit_at: std::cell::Cell::new(f64::NAN), boss: Default::default(), boss_pause: Default::default(), crash_hold: Default::default(), music_cap: std::cell::Cell::new(100.0), ui_last: std::cell::Cell::new(f64::MIN), active: std::cell::Cell::new(true),
        sets: Default::default(), preview: Default::default(), playing: Default::default(), outro: Default::default(), bloom: Default::default(), retry_from_play: Default::default(), dim_level: Default::default(), touch_device: Default::default(), submitting: Default::default(), submission: Default::default(), favourite_sets: Default::default(), play_count: Default::default(), retry_count: Default::default(), frames: Default::default(), replay_to_end: Default::default(), play_tip: Default::default(), ripples: Default::default(), ripple_clock: Default::default(), ripple_play: Default::default(), ui_pan: Default::default(),
        screen: std::cell::Cell::new(Screen::Menu), reload: Default::default(), lib_op: Default::default(), unsubmitted: Default::default(), db_deleted: Default::default(), preview_play: Default::default(), replay_start: Default::default(), play_exit: Default::default(), cursor_auto: std::cell::Cell::new(1.0),
        display: Default::default(), screen_cfg: std::cell::Cell::new((cfg_fs, cfg_lb)), modes, fixed_size, away: Default::default(), opts_shown: Default::default(), compat: std::cell::Cell::new(cfg_compat), threaded: std::cell::Cell::new(cfg_threaded), hdr: std::cell::Cell::new(cfg_hdr), keep_rates: Default::default(), object_k: std::cell::Cell::new(1.0), restart: Default::default(), offset_wizard: Default::default(),
        perf_scan: perf_scan.clone(), perf_found: Mutex::new(perf_rx),
        watch: osm_assets::import::Watch::start(inst.join("Songs")), import_pending: std::cell::Cell::new(true), reimport: Default::default(),
        full_import: Default::default(), changed: Default::default(), watch_mute: Default::default(), last_added: Default::default(), library_gen: Default::default(), menu_bg: Default::default(), seasonal: Default::default(), to_menu: Default::default(), import_job: Default::default(), featured: Default::default(), leaderboards: Default::default(), lb_chan: std::sync::mpsc::channel(), submitted: Default::default(), discord: Default::default(), online: RefCell::new(OnlineUi { net: online::Online::start(&online::id_dir(inst)), overlay: osm_render::online_overlay::OnlineOverlay::new(&skin, builtin), sent: None, mouse: (f32::NAN, 0.0), connected: false }),
        chat: RefCell::new(chat), chat_play: Default::default(), profile_user: Default::default(), menu_idle: Default::default(), last_input: Default::default(), now_playing: Default::default(), watch_osr: Default::default(), renders: Default::default(), watch_replay: Default::default(), open_replay: Default::default(), watch_player: Default::default(), watch_version: Default::default(), watch_online: Default::default(), game_cursor: std::cell::Cell::new((true, f64::MIN, 1.0)), no_input: Default::default(), bg_save: std::cell::Cell::new(BgSave { last: f64::NAN, check: 0.0, input: 0.0, mouse: (0.0, 0.0), changes: 0, screen: Screen::Menu, due: false }),
        downloads: Default::default(), dl_panel: RefCell::new(osm_render::downloads::Panel::new(&skin, builtin)), dl_abort: Default::default(), in_direct: Default::default(),
        row_dls: Default::default(), dl_events: Default::default(), import_rows: Default::default(), import_unpicks: Default::default(), import_chan: mpsc::channel(), import_events: Default::default(), import_progress: Default::default(), import_picks: Default::default(), redownload: Default::default(), pickup: mpsc::channel(), lent_set_ids: Default::default(), goto_set: Default::default(), preview_audio: Default::default(), preview_fade: Default::default(), preview_out: Default::default(), preview_next: Default::default(), preview_t: std::cell::Cell::new(f64::NAN), preview_held: Default::default(),
        scan: std::cell::Cell::new(Some({ let (i, sort) = (inst.to_path_buf(), opts_sort); std::thread::spawn(move || osm_render::select::scan(&i, &sort)) })) };
    // osu!direct shows offline only with something to import
    { let (s, l) = import_installs(ctx.inst); osm_render::direct::set_importable(s.is_some() || l.is_some()) }
    // decode before the menu runs: a sample decoded on first use stalls the frame ~50 ms (the 100 ms exit collapse was skipped entirely)
    // the cfg's screen setup, at once (no transition at start-up)
    let first = ctx.want_setup(&win, 0.0);
    ctx.apply_setup(&mut win, first);
    ctx.bank.preload(UI_SOUNDS);
    // the welcome sequence will play (the menu first, no start-up file): input is off from the start, so what is shown before the menu's
    // first frame (start-up notices, an early sign-in reply) waits for the cover to lift too
    if map.is_none() && open.is_none() { ctx.no_input.set(true); ctx.notes.borrow_mut().set_blocked(true) }
    ctx.import_notices(&win, import_failures);
    // a saved sign-in connects at once (stable's bancho thread starts with the game)
    ctx.sign_in(None, win.get_size().1 as f32);
    // the browser build fell back to WebGL: a notice to switch browsers, once the menu's welcome sequence is over (`run_menu`)
    #[cfg(target_os = "wasi")]
    WEBGL_NOTICE.store(win.webgl_fallback(), Relaxed);
    if let Some(p) = &open { win.push_dropped(p.clone()) }
    // the end of stable's start-up: the import runs in the background, so song select normally opens directly
    ctx.start_import();
    if let Some(m) = map { while game(&mut win, &ctx, Path::new(&m), None) {} } else {
        let (mut last, mut intro) = (None, open.is_none());
        while let Some(mut m) = run_menu(&mut win, &ctx, last.take(), std::mem::take(&mut intro)) {
            // a skin preview started from the play or its ranking screen goes straight to its own play
            loop {
                // a leaderboard replay plays with its own mods and seed, the selected mods come back after it
                if let Some((inputs, mods, seed, player, version, online)) = ctx.watch_replay.take() {
                    let keep = ctx.mods.replace(mods);
                    *ctx.watch_player.borrow_mut() = Some(player);
                    ctx.watch_version.set(Some(version));
                    ctx.watch_online.set(online);
                    PLAY_SEED.store(seed, Relaxed);
                    game(&mut win, &ctx, &m, Some(inputs));
                    ctx.mods.set(keep);
                } else { while game(&mut win, &ctx, &m, None) {} }
                match ctx.preview_play.take() { Some(p) if win.is_open() => m = p, _ => break }
            }
            // the Exit sequence (or a restart, e.g. CompatibilityContext switched in the options) ran during the play / its ranking
            if ctx.exiting.get() { break }
            last = if ctx.to_menu.take() { None } else { Some(m) };
            while win.is_open() && win.is_key_down(Key::Escape) { win.update(); std::thread::sleep(Duration::from_millis(5)) }
        }
    }
    ctx.finish_import();
    // a screen raised for gameplay back at once
    osm_render::brightness::restore();
    ctx.online.borrow_mut().net.exit();
    ctx.save_db(&ctx.sets.borrow());
    // stable's exit: without seasonal backgrounds (Never, or the list failed this session) their cache folder is deleted
    if !ctx.seasonal.borrow().enabled(ctx.opts.borrow().cfg.str("SeasonalBackgrounds").unwrap_or("Sometimes")) { let _ = std::fs::remove_dir_all(ctx.inst.join("Data").join("bg")); }
    let saved = ctx.opts.borrow_mut().save();
    if let Err(e) = saved { eprintln!("saving the cfg: {e}") }
    // stable's restart: the game starts again once this one is gone
    if ctx.restart.get() {
        drop(ctx);
        drop(win);
        if let Ok(exe) = std::env::current_exe() {
            let mut c = std::process::Command::new(exe);
            c.args(&raw).arg("--no-copy");
            #[cfg(unix)] { let e = std::os::unix::process::CommandExt::exec(&mut c); eprintln!("osmium: couldn't restart ({e})") }
            #[cfg(not(unix))] if let Err(e) = c.spawn() { eprintln!("osmium: couldn't restart ({e})") }
        }
    }
    };
    #[cfg(not(target_os = "wasi"))]
    if threaded {
        win.start_draw_thread();
        // (the stack: the game's screens nest deeply, and were written for the main thread's)
        return std::thread::scope(|s| {
            let game = std::thread::Builder::new().name("update".into()).stack_size(32 << 20).spawn_scoped(s, move || {
                // the Wii U: the game on core 2, GX2 and ProcUI on the main thread's core 1, gameplay's draw lists on core 0
                #[cfg(target_os = "cafe")]
                osm_render::cafe::pin_to_core(2);
                run(win)
            }).expect("starting the update thread");
            osm_render::window::pump_until(|| game.is_finished());
        });
    }
    run(win)
}

/// The Threading mode option: multi-threaded unless the cfg says SingleThread (stable mode, `LEGACY=1`: always single-threaded).
/// osmium's hit object brightness (Options > Gameplay, 0-100 % on the screen's own brightness scale; 0 = off; LEGACY=1: off): the light
/// factor showing hit objects and the cursor as the screen would at that brightness, the rest staying at the brightness it has; 1 when off
/// or no screen brightness can be controlled. Asks the system (a few ms): once per play.
fn object_target(cfg: &options::Cfg) -> f32 {
    let p = if osm_render::extras::enabled() { cfg.num("HitObjectLevel", 0.0).clamp(0.0, 100.0) as f32 } else { 0.0 };
    if p <= 0.0 { return 1.0 }
    osm_render::brightness::factor_to(p / 100.0).unwrap_or(1.0)
}

/// osmium's custom speeds (Options > Gameplay): the Double Time / Nightcore and Half Time rates, to the hundredth; stable's 1.5 / 0.75
/// with `LEGACY=1`.
fn user_rates(cfg: &options::Cfg) -> (f64, f64) {
    if !osm_render::extras::enabled() { return osm_beatmap::score::STABLE_RATES }
    let r = |k: &str, d: f64, lo: f64, hi: f64| (cfg.num(k, d).clamp(lo, hi) * 100.0).round() / 100.0;
    (r("RateDoubleTime", 1.5, 1.01, 2.0), r("RateHalfTime", 0.75, 0.5, 0.99))
}

/// osmium's HDR output option (Options > Graphics, default on; read at start: the window's buffers depend on it).
fn hdr_output(cfg: &options::Cfg) -> bool { osm_render::extras::enabled() && cfg.bool("HdrOutput", true) }

fn multi_threaded(cfg: &options::Cfg) -> bool { osm_render::extras::enabled() && cfg.str("ThreadingMode").unwrap_or("MultiThreaded") == "MultiThreaded" }

/// A start-up error: printed, and on Windows also shown in a message box (a double-clicked osmium's console closes when it exits).
fn fatal(msg: &str) -> ! {
    eprintln!("osmium: {msg}");
    // stderr has nowhere to go when double-clicked
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" { fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32; }
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // MB_ICONERROR
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(msg).as_ptr(), wide("osmium!").as_ptr(), 0x10) };
    }
    #[cfg(target_os = "cafe")]
    osm_render::cafe::exit(1);
    #[allow(unreachable_code)]
    std::process::exit(1)
}

/// UI / gameplay-effect sounds kept decoded in `Ctx::bank` (decoded again after a skin switch)
const UI_SOUNDS: &[&str] = &["welcome", "seeya", "menuhit", "menuclick", "menuback", "heartbeat", "menu-play-click|menuhit", "menu-edit-click|menuhit", "menu-freeplay-click|menuhit", "menu-options-click|menuhit", "menu-exit-click|menuhit", "menu-back-click|menuback", "back-button-hover|menuclick", "back-button-click|menuback",
    "menu-multiplayer-click|menuhit", "menu-play-hover|menuclick", "menu-edit-hover|menuclick", "menu-options-hover|menuclick", "menu-exit-hover|menuclick",
    "menu-freeplay-hover|menuclick", "menu-multiplayer-hover|menuclick", "menu-back-hover|menuclick", "menu-direct-click|menuhit", "menu-direct-hover|menuclick", "pause-continue-hover", "pause-retry-hover", "pause-back-hover", "click-short-confirm", "click-short", "check-on", "check-off", "select-expand", "select-difficulty", "sliderbar",
    "pause-loop", "pause-hover", "metronomelow", "pause-continue-click", "pause-retry-click", "pause-back-click", "applause", "combobreak", "sectionpass", "sectionfail", "readys", "count3s", "count2s", "count1s", "gos", "count", "match-confirm", "shutter",
    "key-confirm", "key-delete", "key-movement", "key-press-1", "key-press-2", "key-press-3", "key-press-4", "key-smash-1", "key-smash-2", "key-smash-3", "key-smash-4"];

/// The cfg's `Skin` folder under `Skins/`; "Default" or a missing folder = the built-in skin.
/// No OSMIUM_DATA: the per-user data folder (Linux `$XDG_DATA_HOME/osmium` or `~/.local/share/osmium`, Windows `%LOCALAPPDATA%\osmium` (stable: `%LOCALAPPDATA%\osu!`),
/// macOS `~/Library/Application Support/osmium`) with the folders stable makes at start-up (`Data`, `Data/r`, `Data/a`) and the ones its install ships.
fn default_dir() -> std::io::Result<PathBuf> {
    // the Wii U: the app's folder on the SD card
    if cfg!(target_os = "cafe") { return Ok(osm_assets::local::app_dir()) }
    let env = |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = || env("HOME").map(|h| h.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".local/share" }));
    let base = if cfg!(windows) { env("LOCALAPPDATA") } else if cfg!(target_os = "macos") { home() } else { env("XDG_DATA_HOME").or_else(home) };
    Ok(base.ok_or_else(|| std::io::Error::other("no home folder"))?.join("osmium"))
}

/// `dir` as the data folder, with the folders stable makes at start-up and the ones its install ships.
fn data_folder(dir: PathBuf) -> std::io::Result<PathBuf> {
    for d in ["Songs", "Skins", "Data/r", "Data/a", "Downloads", "Logs"] { std::fs::create_dir_all(dir.join(d))? }
    Ok(dir)
}

/// Put this binary into the default folder (unless it already runs from there; replaced when it differs), so its assets folder lands
/// there too. The copy's path when it should be run instead.
fn copy_to_default() -> std::io::Result<Option<PathBuf>> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let dir = default_dir()?;
    std::fs::create_dir_all(&dir)?;
    if exe.parent() == Some(dir.canonicalize()?.as_path()) { return Ok(None) }
    let copy = dir.join(format!("osmium{}", std::env::consts::EXE_SUFFIX));
    if std::fs::read(&copy).ok() != Some(std::fs::read(&exe)?) {
        eprintln!("osmium: copying itself to {}", copy.display());
        // beside it, then renamed over it (fs::copy keeps the permissions)
        let tmp = copy.with_extension("new");
        std::fs::copy(&exe, &tmp)?;
        std::fs::rename(&tmp, &copy)?;
    }
    Ok(Some(copy))
}

/// Run `copy` with the same arguments in place of this process; returns only if it can't be started.
/// stable's handling of an unhandled error: the crash window, then the game ends (exit code −1). Any thread's panic shows it (stable catches
/// every thread's unhandled exceptions), the first one only, with the panic and its full backtrace as the error text. The window runs as
/// a new process of this binary (`--crash <report file>`), so it works whatever state the game's window and threads are in; the game
/// itself ends once that process has started, closing its window.
fn crash_window_on_panic() {
    let print = std::panic::take_hook();
    #[cfg(any(target_os = "wasi", target_os = "cafe"))]
    let game_thread = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        print(info);
        static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if SHOWN.swap(true, Relaxed) { return }
        osm_render::crash::mark_crashed();
        let p = info.payload();
        let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "Box<dyn Any>".into());
        let at = info.location().map_or(String::new(), |l| format!(" at {l}"));
        // "report an issue..." opens this project's issue tracker (stable: the bug forum of the server's website)
        let report = if osm_render::extras::enabled() { "https://github.com/nmac101/osmium/issues".to_string() } else { format!("{}/forum/viewtopic.php?f=5&t=576", osm_render::bancho::web("osu")) };
        // the browser: no other process to show it; the game's thread does, at once when it is the one that crashed, else at its
        // next window update (this thread then ends alone). No backtrace there (the page's build carries no debug info).
        #[cfg(target_os = "wasi")]
        {
            let error = format!("thread '{}' panicked{at}:\n{msg}", std::thread::current().name().unwrap_or("<unnamed>"));
            osm_render::crash::set_screen(Box::new(move || show_crash(&report, &error)));
            if std::thread::current().id() == game_thread { osm_render::crash::run_screen() }
            return;
        }
        // the Wii U: the same, but a panic aborts once this hook returns, so another thread waits here while the game's thread shows it
        #[cfg(target_os = "cafe")]
        {
            let error = format!("thread '{}' panicked{at}:\n{msg}", std::thread::current().name().unwrap_or("<unnamed>"));
            osm_render::crash::set_screen(Box::new(move || show_crash(&report, &error)));
            if std::thread::current().id() == game_thread { osm_render::crash::run_screen() }
            loop { std::thread::sleep(Duration::from_secs(1)) }
        }
        // Android: the panic and its backtrace go to the system log and the app closes
        // shortcut: no crash window on Android (it is a second window, and an app has one); show it in the game's window like the browser build when wanted
        #[cfg(target_os = "android")]
        { let _ = (report, msg, at); eprintln!("{}", std::backtrace::Backtrace::force_capture()); std::process::exit(-1) }
        #[cfg(not(any(target_os = "wasi", target_os = "cafe", target_os = "android")))]
        {
        let error = format!("thread '{}' panicked{at}:\n{msg}\nstack backtrace:\n{}", std::thread::current().name().unwrap_or("<unnamed>"), std::backtrace::Backtrace::force_capture());
        let file = std::env::temp_dir().join(format!("osmium-crash-{}.txt", std::process::id()));
        let mut c = std::process::Command::new(std::env::current_exe().unwrap_or_default());
        // a restart from the window keeps this run's server
        if let Some(s) = osm_render::bancho::server() { c.env("OSMIUM_SERVER", s); }
        // the game ends as soon as the window's process is started, so its own window closes (it would sit frozen behind the crash window)
        let started = std::fs::write(&file, format!("{report}\n{error}")).is_ok() && c.arg("--crash").arg(&file).spawn().is_ok();
        if !started { fatal(&error) }
        std::process::exit(-1)
        }
    }));
}

/// The crash window for the report `file` (the report link, then the error text), then exit. "restart osu!" starts the game again
/// (stable restarts through its updater's repair).
fn crash_window(file: &Path) -> ! {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    let (report, error) = text.split_once('\n').unwrap_or(("", &text));
    show_crash(report, error)
}

/// The crash window itself, then exit. In the browser "restart osu!" ends the game, which takes the page back to its start.
fn show_crash(report: &str, error: &str) -> ! {
    let res = osm_assets::builtin();
    let builtin: Vec<&Resources> = res.iter().collect();
    let picture = std::fs::read(osm_assets::local::dir().join("osu_crash.png")).ok().and_then(|b| osm_assets::decode_png(&b));
    // port-only: osmium's crash sound plays as the window opens (kept alive while it is up)
    let sound = osm_audio::Engine::start(None, 0.0);
    if let Some(s) = osm_audio::decode_wav(include_bytes!("../../../assets/crash.wav")).filter(|_| osm_render::extras::enabled()) { sound.hits(vec![osm_audio::Hit { t: 0.0, s: Arc::new(s), vol: 1.0, pan: 0.0, rate: 1.0 }]) }
    match osm_render::crash::show(error, picture, &builtin, || open_url(report)) {
        Ok(osm_render::crash::Choice::Restart) => {
            // already where it runs from (it copied itself there at the first start)
            // shortcut: the Wii U can't start itself again; it goes back to the menu
            #[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
            if let Err(e) = std::process::Command::new(std::env::current_exe().unwrap_or_default()).arg("--no-copy").spawn() { eprintln!("osmium: couldn't restart ({e})") }
        }
        Ok(osm_render::crash::Choice::Close) => {}
        // the game is gone already: the error is all that's left to show
        Err(e) => fatal(&format!("can't open the crash window ({e}):\n{error}")),
    }
    #[cfg(target_os = "cafe")]
    osm_render::cafe::exit(0);
    #[allow(unreachable_code)]
    std::process::exit(0)
}

fn relaunch(copy: &Path, args: &[String]) {
    let mut c = std::process::Command::new(copy);
    c.args(args);
    #[cfg(unix)] let e = std::os::unix::process::CommandExt::exec(&mut c);
    #[cfg(not(unix))] let e = match c.status() { Ok(s) => std::process::exit(s.code().unwrap_or(1)), Err(e) => e };
    eprintln!("osmium: couldn't start {} ({e}); running from here", copy.display());
}

/// The chosen skin's folder (matched case-insensitively, as on Windows). Asked every frame (`reskin`), so it comes from the remembered
/// listing of `Skins`: a stat is an SD card round trip on the Wii U.
fn skin_dir(inst: &Path, cfg: &options::Cfg) -> Option<PathBuf> {
    osm_assets::find_ci_name(&inst.join("Skins"), cfg.str("Skin").filter(|n| *n != "Default" && !n.is_empty())?)
}

/// `Ctx::pickup` messages: the lookup's answer (None: nothing found), the dialog's large thumbnail and preview file.
enum Pickup { Found(Option<osm_render::direct::OnlineMap>), BigThumb(u32, Option<osm_assets::Image>), Preview(u32, Option<PathBuf>) }

/// Where a screen goes after `Ctx::open_files` (stable's returned `OsuModes`): nowhere, song select (re-entered when open), the menu.
#[derive(PartialEq)]
enum Goto { Stay, Select, Menu }

/// The screen `Ctx::open_files` runs in
#[derive(PartialEq, Clone, Copy, Debug)]
enum Screen { Menu, Select, Play, Rank, Import, Direct, Wizard }

/// The background save: last save, last check, last input (ms on `Ctx::t0`), the mouse then, screen changes since the save, the screen.
#[derive(Clone, Copy)]
struct BgSave { last: f64, check: f64, input: f64, mouse: (f32, f32), changes: u32, screen: Screen, /// left for song select to run
    due: bool }

/// A running import (on its thread): status lines, the full-process question, failures, the new library.
enum ImportMsg { Line(String), Ask, Failures(Vec<osm_assets::import::Failure>), /// the new library and its last-added map
    Done(Vec<Vec<osm_render::select::Diff>>, Option<PathBuf>) }
struct ImportJob { rx: mpsc::Receiver<ImportMsg>, ans: Option<mpsc::Sender<bool>>, asked: bool, worker: std::thread::JoinHandle<()> }

impl Ctx<'_> {
    /// Start the import thread unless one runs (stable calls it at the end of start-up, with no screen
    /// attached, and when the BeatmapImport screen opens). The worker: wait for the library (the start-up scan), import the loose files in
    /// Songs/; anything imported or changed cancels a full process; a full process over 1000 maps asks first
    /// (`BeatmapImport_FullProcess`; no = done, unprocessed); then: changed folders are read again ("Loading new files
    /// only..."), a full process (or an empty library) reads every folder ("Reloading database...", "Removed {0} beatmaps...", "Loaded {0}
    /// maps."). The watcher is off meanwhile (`EnableRaisingEvents = false`).
    // shortcut: the folder-count check against osu!.db ("A change was detected in your beatmaps folder while osu! was closed") is not ported:
    // the port never writes osu!.db, so its count would always be stale
    fn start_import(&self) {
        use osm_assets::import;
        use osm_render::select::rescan;
        if self.import_job.borrow().is_some() { return }
        self.watch.mute();
        let scan = self.scan.take();
        let old = std::mem::take(&mut *self.sets.borrow_mut());
        // a full process reads the played flags back from osu!.db
        if !old.is_empty() { self.save_db(&old) }
        let (full, mut changed) = (self.full_import.take(), std::mem::take(&mut *self.changed.borrow_mut()));
        let sort = self.opts.borrow().cfg.str("TreeSortMode2").unwrap_or("Title").to_string();
        let loc = self.opts.borrow().strings().clone();
        let l = move |k: &str| loc.get(k).cloned().unwrap_or_else(|| k.to_string());
        let (tx, rx) = mpsc::channel();
        let (ans_tx, ans_rx) = mpsc::channel::<bool>();
        let inst = self.inst.to_path_buf();
        let worker = std::thread::spawn(move || {
            let old = scan.map_or(old, |h| h.join().unwrap_or_default());
            let songs = inst.join("Songs");
            let line = |s: String| { let _ = tx.send(ImportMsg::Line(s)); };
            let mut failures = vec![];
            // "Importing {0}", names over 50 characters cut with "..."
            let imported = import::songs(&songs, &mut failures, &mut |n| {
                let u: Vec<u16> = n.encode_utf16().collect();
                line(l("BeatmapImport_Importing").replace("{0}", &if u.len() > 50 { String::from_utf16_lossy(&u[..50]) + "..." } else { n.to_string() }))
            });
            if !failures.is_empty() { let _ = tx.send(ImportMsg::Failures(failures)); }
            let full = full && imported.is_none() && changed.is_empty();
            for d in imported.into_iter().flatten() { if !changed.contains(&d) { changed.push(d) } }
            if full && old.iter().map(Vec::len).sum::<usize>() > 1000 {
                let _ = tx.send(ImportMsg::Ask);
                if !ans_rx.recv().unwrap_or(false) { let _ = tx.send(ImportMsg::Done(old, None)); return }
            }
            let before: std::collections::HashSet<PathBuf> = old.iter().flatten().map(|d| d.path.clone()).collect();
            let mut sets = old;
            if !changed.is_empty() {
                line(l("BeatmapManager_LoadingNewFilesOnly"));
                sets = rescan(&inst, &sort, sets, Some(&changed), &mut |f| line(f.to_string()));
            }
            if (changed.is_empty() && full) || sets.is_empty() {
                line(l("BeatmapManager_ReloadingDatabase"));
                let removed = sets.iter().flatten().filter(|d| !d.path.exists()).count();
                sets = rescan(&inst, &sort, vec![], None, &mut |f| line(f.to_string()));
                if removed > 0 { line(l("BeatmapManager_RemoveMissingMaps").replace("{0}", &removed.to_string())) }
                line(l("BeatmapManager_LoadedMaps").replace("{0}", &sets.iter().map(Vec::len).sum::<usize>().to_string()));
            }
            let last = osm_render::select::last_added(&before, &sets, &changed);
            let _ = tx.send(ImportMsg::Done(sets, last));
        });
        *self.import_job.borrow_mut() = Some(ImportJob { rx, ans: Some(ans_tx), asked: false, worker });
    }

    /// Every frame, on any screen: the running import's messages (lines go to the import screen when one is open, else nowhere). True when it
    /// finished: the library is replaced and the import flag cleared.
    fn poll_import(&self, win: &Window, mut screen: Option<&mut osm_render::beatmap_import::ImportScreen>) -> bool {
        let mut job = self.import_job.borrow_mut();
        let Some(j) = job.as_mut() else { return false };
        let (now, h) = (self.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        let mut done = None;
        for m in j.rx.try_iter() {
            match m {
                ImportMsg::Line(s) => if let Some(sc) = screen.as_deref_mut() { sc.post(&s, now, h) },
                ImportMsg::Failures(f) => self.import_notices(win, f),
                ImportMsg::Ask => {
                    use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
                    let o = self.opts.borrow();
                    self.dialogs.borrow_mut().show(Dialog::new(o.l("BeatmapImport_FullProcess")).opt(o.l("General_Confirm"), YELLOW_GREEN, Some("full-process")).opt(o.l("General_Cancel"), ORANGE_RED, None));
                    j.asked = true;
                }
                ImportMsg::Done(sets, last) => { if last.is_some() { *self.last_added.borrow_mut() = last } done = Some(sets) }
            }
        }
        // the dialog closing any other way than Confirm is a no
        if j.asked && (self.dialog_pick.get() == Some("full-process") || !self.dialogs.borrow().active()) {
            j.asked = false;
            if let Some(t) = j.ans.take() { let _ = t.send(self.dialog_pick.take() == Some("full-process")); }
        }
        let Some(sets) = done else { return false };
        if let Some(j) = job.take() { let _ = j.worker.join(); }
        self.watch.unmute();
        *self.sets.borrow_mut() = sets;
        self.library_gen.set(self.library_gen.get() + 1);
        self.import_pending.set(false);
        true
    }

    /// Before quitting: a running import still has to finish its moves (a pending question is a no).
    fn finish_import(&self) {
        if let Some(mut j) = self.import_job.borrow_mut().take() { j.ans.take(); let _ = j.worker.join(); }
    }
}

/// BeatmapImport mode, entered instead of song select while the import flag is set or an import runs:
/// normally only when song select opens before the start-up import finished, after F5, or after Songs/ changed. It shows at once
/// (no fade-in), attaches to the running import or starts one, and fades out to song select once it finished.
fn run_import(win: &mut Window, ctx: &Ctx, sfx: &osm_audio::Engine) {
    close_options(ctx);
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    let mut screen = osm_render::beatmap_import::ImportScreen::new(&ctx.skin(), ctx.builtin, now);
    screen.post(&ctx.opts.borrow().l("BeatmapImport_CheckingForNewFiles"), now, win.get_size().1 as f32);
    let (_, _, ft) = ctx.fade.get();
    ctx.fade.set((0.0, Fade::Idle, ft));
    ctx.start_import();
    let (mut done, mut hist): (bool, Vec<Input>) = (false, vec![]);
    while win.is_open() {
        win.update();
        let (w, h) = win.get_size();
        if w == 0 || h == 0 { std::thread::sleep(Duration::from_millis(16)); continue }
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        ctx.screen.set(Screen::Import);
        let taken = ctx.volume(win, volume::Mode::Select, sfx, &ctx.bank);
        if ctx.poll_import(win, Some(&mut screen)) { done = true; ctx.fade_out(false) }
        if done && ctx.faded() { break }
        let mut cv = osm_render::draw::Canvas::new(w, h, 0);
        screen.draw(&mut cv, now);
        let (mx, my) = win.get_mouse_pos();
        track_cursor(&mut hist, Input { t: now as i32, x: mx, y: my, keys: if taken.mouse { 0 } else { win.mouse_buttons() } });
        osm_render::skinned::draw_cursor_inputs(&mut cv, &ctx.sprites(), &hist, now as i32, h as f32 / 480.0, |x, y| (x, y));
        ctx.present(win, cv);
        ctx.limit(win);
    }
}

/// 2 idle, 1 fading in, 0 fading out, 3 faded out (screen change due)
#[derive(Clone, Copy, PartialEq)]
enum Fade { Idle, In, Out, Done }

/// stable's shared random generator
fn rng() -> std::sync::MutexGuard<'static, osm_beatmap::random::Random> { osm_beatmap::random::shared() }

/// stable's random song pick (`MusicControl.ChooseRandomSong`, no play pool): `Next(0, count − 1)`, so the last map never comes up;
/// up to 100 re-rolls while `reject` holds.
fn random_song(count: usize, reject: impl Fn(usize) -> bool) -> usize {
    // no maps (a fresh data folder): nothing to ask `reject` about
    if count == 0 { return 0 }
    let top = (count as i32 - 1).max(0);
    let mut r = rng().next_range(0, top) as usize;
    for _ in 0..100 { if !reject(r) { break } r = rng().next_range(0, top) as usize }
    r
}

/// `ChooseRandomSong` with a play pool: `Next(0, count)` (the whole pool), up to 100 re-rolls while `reject`.
fn random_in_pool(count: usize, reject: impl Fn(usize) -> bool) -> usize {
    if count == 0 { return 0 }
    let mut r = rng().next_range(0, count as i32) as usize;
    for _ in 0..100 { if !reject(r) { break } r = rng().next_range(0, count as i32) as usize }
    r
}

/// Title screen + menu. `Some(map)` = the map picked in song select; `None` = exit. `back_to`: the map just played, reopens song select on it.
/// Next menu tip: with ShowMenuTips (default on), `MenuTip_{n+1}` for n = cfg MenuTip mod 30, and MenuTip
/// advances (saved on exit).
fn menu_tip(ctx: &Ctx) -> Option<String> {
    let mut o = ctx.opts.borrow_mut();
    if !o.cfg.bool("ShowMenuTips", true) { return None }
    let n = (o.cfg.num("MenuTip", 0.0) as i64).rem_euclid(30);
    o.cfg.set("MenuTip", ((n + 1) % 30).to_string());
    o.loc(&format!("MenuTip_{}", n + 1)).map(str::to_string)
}

/// (sync beat, beat length) of the playing track on stable's audio clock, for the back chevron's heartbeat
fn music_beat(track: Option<&menu::Track>, engine: Option<&osm_audio::Engine>) -> Option<(i64, f64)> {
    let t = track?;
    menu::audio_clock(&t.bm, t.offset, engine?.song_time()).map(|c| (c.sync_beat, c.beat_len))
}

/// stable's audio clock offset outside gameplay (playback rate 100 %): 24 ms for maps older than format v5, + the map's local and
/// online offsets, − the universal offset, truncated
fn clock_offset(format_version: i32, local_online: i32, cfg: &options::Cfg) -> f64 {
    ((if format_version < 5 { 24.0 } else { 0.0 }) + local_online as f64 - cfg.num("Offset", 0.0)).trunc()
}

/// Refresh `track.offset` (its local + online offsets looked up in `sets` when the track changes, kept in `cache`).
fn refresh_track_offset(track: &mut Option<menu::Track>, sets: &[Vec<osm_render::select::Diff>], cache: &mut Option<(PathBuf, i32)>, cfg: &options::Cfg) {
    let Some(t) = track.as_mut() else { return };
    if cache.as_ref().is_none_or(|c| c.0 != t.path) {
        *cache = Some((t.path.clone(), sets.iter().flatten().find(|d| d.path == t.path).map_or(0, |d| d.offsets.0 + d.offsets.1)));
    }
    t.offset = clock_offset(t.bm.format_version, cache.as_ref().map_or(0, |c| c.1), cfg);
}

/// `intro`: play the startup intro first.
/// Every mode change closes the options panel (when the new mode differs) and the mode-specific dialogs (account creation).
fn close_options(ctx: &Ctx) {
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    ctx.opts.borrow_mut().set_open(false, now);
    ctx.account.borrow_mut().mode_changed(now);
}

fn run_menu(win: &mut Window, ctx: &Ctx, back_to: Option<PathBuf>, intro: bool) -> Option<PathBuf> {
    close_options(ctx);
    win.set_title("osu!");
    let mut maps = menu::scan_maps(&ctx.inst.join("Songs"));
    let had_maps = !maps.is_empty();
    let skin = ctx.skin();
    if ctx.menu_bg.get() == 0 { ctx.menu_bg.set(rng().next_range(1, 8) as u32) }
    // a track change (after 5 s of game time), entering the menu again (the mode-change hook) or the
    // seasonal option changing re-picks the background: a seasonal one once the list is in, else the skin's
    // `menu-background.jpg`, else the next built-in `menu-background-N` (1..=7 in turn)
    let bg_dir = ctx.inst.join("Data").join("bg");
    let seasonal_mode = || ctx.opts.borrow().cfg.str("SeasonalBackgrounds").unwrap_or("Sometimes").to_string();
    let next_bg = |m: &mut menu::Menu, now: f64| {
        let mut s = ctx.seasonal.borrow_mut();
        if s.enabled(&seasonal_mode()) && s.ready() {
            let (handled, img) = s.show(&bg_dir, m.online_bg_pending(now));
            if let Some(i) = img { m.set_bg(Arc::new(i), true, now) }
            if handled { return }
        }
        match m.skin_bg() {
            Some(b) => m.set_bg(b, false, now),
            None => {
                ctx.menu_bg.set(((ctx.menu_bg.get() + 1) % 8).max(1));
                if let Some(img) = menu::MenuSprites::builtin_bg(ctx.builtin, ctx.menu_bg.get()) { m.set_bg(Arc::new(img), false, now) }
            }
        }
    };
    // the first menu starts the list request (the startup mode change); the background shows once it is in
    if ctx.seasonal.borrow().enabled(&seasonal_mode()) { ctx.seasonal.borrow_mut().ready(); }
    let mut last_seasonal = seasonal_mode();
    let sprites = menu::MenuSprites::load(&skin, ctx.builtin, ctx.menu_bg.get()).expect("menu sprites");
    // the skin the menu's sprites are from (another screen opened from here can change it)
    let skin_now = || (ctx.skin_dir.borrow().clone(), ctx.hires_applied.get());
    let mut menu_skin = skin_now();
    let bank = &ctx.bank;
    let t0 = Instant::now();
    let mut m = menu::Menu::new(sprites, 0.0);
    m.my_pc_sucks = ctx.opts.borrow().cfg.bool("MyPcSucks", false);
    m.play_mode = last_play_mode(ctx);
    // stable's game clock on the menu's: the background parallax and the intro visualiser run on it
    m.game_start = -(t0.duration_since(ctx.t0).as_secs_f64() * 1000.0);
    m.set_tip(menu_tip(ctx), 0.0);
    // stable counts difficulties; online text whenever a username is configured, signed in or not
    let count_maps = || std::fs::read_dir(ctx.inst.join("Songs")).into_iter().flatten().flatten().filter_map(|d| std::fs::read_dir(d.path()).ok())
        .map(|f| f.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "osu")).count()).sum::<usize>();
    // the library as of this count / track list (a new menu reads both again in stable; here: after song select imported)
    let (n_maps, mut lib_gen) = (std::cell::Cell::new(count_maps()), ctx.library_gen.get());
    let set_info = |m: &mut menu::Menu| {
        let o = ctx.opts.borrow();
        // offline nothing can be signed in to: the clock text
        let online = osm_render::bancho::offline() || o.cfg.str("Username").is_some_and(|u| !u.is_empty());
        let fmt = o.l(if online { "Menu_GeneralInformation" } else { "Menu_GeneralInformation_Offline" });
        m.set_info(fmt, online.then(|| o.l("Menu_RunningSeconds")), n_maps.get(), -(ctx.t0.elapsed().as_secs_f64() * 1000.0));
    };
    set_info(&mut m);
    let mut lang_gen = ctx.opts.borrow().lang_gen;
    // menu sounds go through their own stream so they play while the music is paused / stopped
    let sfx = osm_audio::Engine::start(None, 0.0);
    // the menu / song-select clicks go through the UI sound call; the carousel's select-expand etc. do not
    // the welcome / farewell voices: only with MenuVoice; the skin's first for supporters (stable's source 3), else built-in (`extras::supporter_skin`)
    let voice = |s: &str| matches!(s, "welcome" | "seeya");
    let play = |s: &[&str]| sfx.hits(s.iter().map(|s| ctx.ui_voice(s)).filter(|(s, _)| !s.starts_with("click-short") || ctx.ui_sound())
        .filter(|(s, _)| !voice(s) || ctx.opts.borrow().cfg.bool("MenuVoice", true))
        // the cookie's hover heartbeat: only with window focus, at the music level (stable's volumeMusicFade)
        .filter(|(s, _)| *s != "heartbeat" || ctx.active.get())
        .filter_map(|(s, pan)| Some((if voice(s) && !osm_render::extras::supporter_skin() { bank.builtin(s) } else { bank.named(s) }?, pan, if s == "heartbeat" { (ctx.music_k.get() / 100.0) as f32 } else { 1.0 })))
        .map(|(s, pan, vol)| osm_audio::Hit { rate: 1.0, t: 0.0, s, vol, pan }).collect());
    // random track; the title screen plays songs from their start (only song select uses the preview point)
    let mut idx = random_song(maps.len(), |r| !maps[r].audio);
    let mut loader = Loader::new();
    // the Jump To window (music controls' list button, J, F6) and its picks waiting for this frame's track handling
    let mut jump = osm_render::jump_to::JumpTo::new(ctx.builtin);
    let mut jump_events = vec![];
    // the intro plays circles! from its start; the menu moves on to Songs/ when it ends
    // (MenuMusic off: no circles!, and no music at all until the cover lifts, when a random song starts)
    let menu_music = ctx.opts.borrow().cfg.bool("MenuMusic", true);
    let circles = if intro && back_to.is_none() && menu_music { menu::intro_track(ctx.builtin) } else { None };
    let intro_start = circles.is_some();
    // circles! is still the track (stable's `welcomeMap` check: only the intro's menu, until another track loads)
    let mut welcome = intro_start;
    let mut track = circles;
    let mut first_track_at = (intro && back_to.is_none() && !menu_music).then_some(f64::INFINITY);
    let play_exit = ctx.play_exit.take();
    if track.is_none() && first_track_at.is_none() { match &back_to { Some(p) => { loader.request(p, true); loader.resume = play_exit }, None => if let Some(e) = maps.get(idx) { loader.request(&e.path, false) } } }
    let mut open_select = back_to.is_some();
    // osu!direct chosen: opens instead of song select once the menu faded out
    let (mut direct_next, mut open_direct) = (false, false);
    // reopened after a play: song select stays on the map just played; opened from the menu: a random map
    let mut after_play = back_to.is_some();
    // the intro's music starts with its transition (below)
    let mut engine = if intro { None } else { track.as_ref().map(|t| osm_audio::Engine::start(Some(t.music.clone()), 0.0)) };
    // stable's transition waits until 5 frames have been rendered (checked at once, then every 50 ms); until then the black cover shows
    let mut intro_check = intro.then(|| t0.elapsed().as_secs_f64() * 1000.0);
    if intro { m.hold_intro(); ctx.no_input.set(true) }
    let (mut paused, mut resume_at) = (false, 0.0f64);
    // The user stopped / paused the music, so its end does not start another track; track history: back / forward
    let mut user_stopped = false;
    let (mut back, mut fwd): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
    m.set_permanent_info(ctx.opts.borrow().cfg.bool("PermanentSongInfo", false));
    // SortTitleAuto: "ArtistUnicode - TitleUnicode" with ShowUnicode when the map has both, else "Artist - Title" ("Title" without an artist,
    // the file name without either)
    let np = |t: &menu::Track| {
        let g = |k: &str| t.bm.metadata.get(k).cloned().unwrap_or_default();
        let (au, tu) = (g("ArtistUnicode"), g("TitleUnicode"));
        if show_unicode(&ctx.opts.borrow().cfg) && !au.is_empty() && !tu.is_empty() { format!("{au} - {tu}") }
        else if !g("Artist").is_empty() { format!("{} - {}", g("Artist"), g("Title")) }
        else if !g("Title").is_empty() { g("Title") } else { t.path.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned()) }
    };
    // the intro runs on wall time from the transition's start, like stable's scheduler; circles! is only started on the next update
    // (`music_due`), so a slow frame here makes the cover lift that much before the drop, as on stable
    let mut music_due = false;
    let start_transition = |m: &mut menu::Menu, track: &Option<menu::Track>, first_track_at: &mut Option<f64>, now: f64| {
        let start = now;
        m.start_intro(start);
        if let Some(at) = first_track_at.as_mut() { *at = start + 2558.0 - 120.0 }
        if let Some(t) = track { m.now_playing(np(t), now) }
    };
    if let (false, Some(t)) = (intro, &track) { m.now_playing(np(t), t0.elapsed().as_secs_f64() * 1000.0) }
    let (mut close, mut close_pending, mut reload_menu, mut wizard_next) = (false, false, false, false);
    // the current track's local + online offsets (looked up when the track changes)
    let mut track_offsets: Option<(PathBuf, i32)> = None;
    loop {
        win.update();
        // closing the window starts the Exit sequence (outro + window fade) instead, unless it already runs or the welcome sequence
        // does: then it closes at once (osmium's own). Stable (extras off) defers the Exit until the welcome sequence ends.
        // shortcut: stable waits until the intro's end + 170 ms, this waits for `welcome_done`
        let t = t0.elapsed().as_secs_f64() * 1000.0;
        // (song select about to open, e.g. back from a play: the close is its own, the Exit runs over it as in stable. Taken here, the
        // menu's Exit started, "seeya" played, and song select still opened the same frame)
        if !open_select && m.exit_progress(t).is_none() && (m.welcome_done(t) || !osm_render::extras::enabled()) && win.take_close_request() { close_pending = true }
        if close_pending && m.welcome_done(t) { (close, close_pending) = (true, false) }
        if !win.is_open() { return None }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        if std::mem::take(&mut music_due) { engine = track.as_ref().map(|t| osm_audio::Engine::start(Some(t.music.clone()), 0.0)) }
        if let Some(at) = intro_check.filter(|&at| now >= at) {
            if ctx.frames.get() >= 5 { intro_check = None; music_due = true; start_transition(&mut m, &track, &mut first_track_at, now) } else { intro_check = Some(at + 50.0) }
        }
        let (w, h) = win.get_size();
        if w == 0 || h == 0 { std::thread::sleep(Duration::from_millis(16)); continue }
        if let Some(p) = m.cursor_warp(now, (w, h)) { win.set_mouse_pos(p) }
        ctx.watch_songs(win, false);
        // the background import finished: its new maps can play here (stable's menu picks from the live list)
        if ctx.poll_import(win, None) { maps = menu::scan_maps(&ctx.inst.join("Songs")) }
        let dropped = win.take_dropped();
        let goto = ctx.open_files(win, &dropped, Screen::Menu);
        if goto == Goto::Select && !ctx.fading_out() { ctx.fade_out(false) }
        // first-run downloads, decided once: only when the menu is the session's first mode; a start-up file
        // whose mode replaces it (song select here; it arrives as a drop on the first frame) means no downloads
        ctx.featured.get_or_init(|| if goto != Goto::Select && osm_render::direct::available() {
            for (id, name, title) in featured::start(ctx.inst, had_maps) { ctx.downloads.borrow_mut().add(id, &name, &title, false, 0); }
        });
        let mouse = win.get_mouse_pos();
        ctx.opts.borrow_mut().beat = music_beat(track.as_ref(), engine.as_ref());
        ctx.screen.set(Screen::Menu);
        ctx.menu_idle.set(m.idle());
        let taken = ctx.volume(win, volume::Mode::Menu, &sfx, bank);
        // a reload (stable's re-entry of the mode): out and back in, like coming back from song select
        if ctx.reload.take() && !ctx.fading_out() { reload_menu = true; ctx.fade_out(false) }
        // a skin preview's play (stable's mode change to Play)
        if ctx.preview_play.borrow().is_some() && !ctx.fading_out() { ctx.fade_out(false) }
        // the offset wizard (a mode of its own), with the menu's track
        if ctx.offset_wizard.take() && !ctx.fading_out() && wizard_ready(ctx, track.as_ref(), win.get_size().1 as f32) { wizard_next = true; ctx.fade_out(false) }
        if ctx.faded() { if let Some(p) = ctx.preview_play.take() { return Some(p) } }
        // the language changed (stable reloads the menu): its texts
        if std::mem::replace(&mut lang_gen, ctx.opts.borrow().lang_gen) != lang_gen { set_info(&mut m); m.set_tip(menu_tip(ctx), now) }
        let down = win.mouse_buttons();
        let mut keys = vec![];
        for (k, c) in [(Key::KeyP, 'p'), (Key::KeyE, 'e'), (Key::KeyO, 'o'), (Key::KeyQ, 'q'), (Key::Escape, '\x1b'), (Key::KeyZ, 'z'), (Key::KeyX, 'x'), (Key::KeyC, 'c'),
            (Key::KeyV, 'v'), (Key::KeyR, 'r'), (Key::KeyJ, 'j'), (Key::KeyD, 'd'), (Key::ArrowLeft, '\u{2190}'), (Key::ArrowRight, '\u{2192}'), (Key::F1, '\u{F001}'), (Key::F2, '\u{F002}'),
            (Key::F3, '\u{F003}'), (Key::F4, '\u{F004}'), (Key::F5, '\u{F005}'), (Key::F6, '\u{F006}')] { if win.is_key_pressed(k) { keys.push(c) } }
        ctx.alt_enter(win);
        // arrows the volume overlay used are not track changes
        if taken.keys { keys.retain(|c| !"\u{2190}\u{2192}".contains(*c)) }
        if ctx.opts_took.get() { keys.clear() }
        let song_ms = engine.as_ref().map_or(resume_at, |e| e.song_time());
        // stable's audio clock offset for the menu track (the universal offset can change in the options at any time)
        refresh_track_offset(&mut track, &ctx.sets.borrow(), &mut track_offsets, &ctx.opts.borrow().cfg);
        let len_ms = track.as_ref().map_or(0.0, |t| t.music.len_ms());
        let audio = menu::Audio { track: track.as_ref(), song_ms, playing: engine.is_some() && !paused, level: (ctx.music_k.get() / 100.0) as f32 };
        // while fading out to song select the menu runs on without input
        if ctx.fading_out() { keys.clear() }
        // the Jump To window takes the input; stable passes its keys to the music controls first (the menu's music keys)
        if ctx.fading_out() { jump.close(now) }
        if jump.active() {
            let free = |k: Key| !taken.keys && !ctx.opts_took.get() && win.is_key_pressed(k);
            let ji = osm_render::jump_to::In { mouse: if taken.mouse { (-1e4, -1e4) } else { mouse }, buttons: if taken.mouse { 0 } else { down }, wheel: if taken.wheel { 0.0 } else { win.wheel() },
                edits: if taken.keys || ctx.opts_took.get() { &[] } else { win.edits() }, up: free(Key::ArrowUp), down: free(Key::ArrowDown),
                enter: free(Key::Enter) || free(Key::NumpadEnter), escape: free(Key::Escape) };
            let cur = (!maps.is_empty()).then_some(idx);
            play(&jump.update(now, &ji, cur, (w, h)));
            jump_events.extend(jump.take_events());
            keys.retain(|c| "zxcvrj\u{2190}\u{2192}\u{F001}\u{F002}\u{F003}\u{F004}\u{F005}\u{F006}".contains(*c));
        }
        m.music_over_dialog = jump.taking_input();
        m.confirm_exit = ctx.opts.borrow().cfg.bool("ConfirmExit", false) || ctx.downloading();
        m.snow_on = ctx.opts.borrow().cfg.bool("MenuSnow", false);
        m.parallax_on = ctx.opts.borrow().cfg.bool("MenuParallax", true);
        let (sounds, mut action) = m.update(now, mouse, down, &keys, (w, h), &audio, taken.mouse || ctx.fading_out() || jump.taking_input() || !win.mouse_inside());
        play(&sounds);
        if std::mem::take(&mut close) { if m.confirm_exit { action = menu::Action::ConfirmExit } else { play(&m.exit(now)) } }
        if ctx.dialog_pick.take() == Some("exit") { play(&m.exit(now)) }
        // a restart (CompatibilityContext) exits first
        if ctx.restart.get() && m.exit_progress(now).is_none() { play(&m.exit(now)) }
        if m.exit_progress(now).is_some() { ctx.mark_exit() }
        let cnow = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        if let Some(t) = m.tooltip() { ctx.tip.borrow_mut().set(Some(t), cnow) }
        let notice = |s: &str| ctx.notice.borrow_mut().show(s, 1000.0, cnow, h as f32);
        // random track: not the playing song's title, with its audio file (up to 100 re-rolls)
        let cur_title = track.as_ref().map(|t| { let m = |k: &str| t.bm.metadata.get(k).cloned().unwrap_or_default();
            menu::sort_title(&m("Artist"), &m("Title"), &t.path.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned())) });
        // while the Jump To window is open, random picks come from its rows (stable's play pool)
        let pool = jump.pool();
        let random = |_cur: usize| if pool.is_empty() { random_song(maps.len(), |r| cur_title.as_ref() == Some(&maps[r].sort_title) || !maps[r].audio) }
            else { pool[random_in_pool(pool.len(), |k| cur_title.as_ref() == Some(&maps[pool[k]].sort_title) || !maps[pool[k]].audio)] };
        let mut next_track = None;
        for e in std::mem::take(&mut jump_events) {
            use osm_render::jump_to::Event;
            match e {
                // the pick becomes the current map; stable then asks for a random song from the pool without forcing it (the draws
                // happen, the current map stays) and loads its music, continuing it when it's already playing, then pushes it on the history
                Event::Select { map, play } => if play {
                    let title = maps.get(map).map(|e| e.sort_title.clone());
                    random_in_pool(pool.len(), |k| title.as_ref() == Some(&maps[pool[k]].sort_title) || !maps[pool[k]].audio);
                    let same = maps.get(map).zip(track.as_ref()).is_some_and(|(e, t)| e.path.parent() == t.path.parent());
                    if same { idx = map } else { next_track = Some(map) }
                    back.push(map);
                } else { idx = map }
                Event::Closed { selected } => if selected { user_stopped = false }
            }
        }
        use osm_render::music::Music;
        match action {
            // Solo: song select once the screen faded to black
            menu::Action::Solo => ctx.fade_out(false),
            menu::Action::Direct => if !ctx.fading_out() { direct_next = true; ctx.fade_out(false) }
            menu::Action::Exit => {}
            menu::Action::NotImplemented => ctx.not_implemented(h as f32),
            menu::Action::User => ctx.user_panel(true),
            // stable opens the server's website
            menu::Action::Copyright => if !ctx.chat.borrow().visible() { open_url(&if osm_render::extras::enabled() { "https://github.com/nmac101/osmium".to_string() } else { format!("{}/", osm_render::bancho::web("osu")) }) },
            // One prompt at a time; the text is hard-coded English in stable
            menu::Action::ConfirmExit => if !ctx.dialogs.borrow().active() && m.exit_progress(now).is_none() { ctx.exit_prompt() }
            // the Options action only opens; the panel runs on the ctx clock, not the menu's
            menu::Action::Options => ctx.opts.borrow_mut().open(ctx.t0.elapsed().as_secs_f64() * 1000.0),
            // the music control handlers
            menu::Action::Music(Music::Next) => {
                notice(">> Next");
                back.push(idx);
                next_track = Some(fwd.pop().unwrap_or_else(|| random(idx)));
            }
            menu::Action::Music(Music::Random) => { back.push(idx); next_track = Some(random(idx)) }
            menu::Action::Music(Music::Prev) => {
                notice("<< Prev");
                next_track = Some(match back.pop() { Some(b) => { fwd.push(idx); b } None => idx });
            }
            // Play: unpause, else restart the track
            menu::Action::Music(Music::Play) => {
                notice("Play");
                if let Some(mut e) = engine.take() { e.stop() }
                let from = if paused && !user_stopped { resume_at } else { 0.0 };
                engine = track.as_ref().map(|t| osm_audio::Engine::start(Some(t.music.clone()), from));
                (paused, user_stopped) = (false, false);
            }
            menu::Action::Music(Music::Pause) => {
                notice(if paused { "Unpause" } else { "Pause" });
                if let Some(mut e) = engine.take() { resume_at = song_ms; e.stop(); paused = true }
                else if let Some(t) = &track { engine = Some(osm_audio::Engine::start(Some(t.music.clone()), resume_at)); paused = false }
                user_stopped = paused;
            }
            menu::Action::Music(Music::Stop) => {
                notice("Stop Playing");
                if let Some(mut e) = engine.take() { e.stop() }
                (resume_at, paused, user_stopped) = (0.0, true, true);
            }
            menu::Action::Music(Music::Seek(f)) => {
                let to = f as f64 * len_ms;
                if let Some(mut e) = engine.take() { e.stop(); engine = track.as_ref().map(|t| osm_audio::Engine::start(Some(t.music.clone()), to)) } else { resume_at = to }
            }
            menu::Action::Music(Music::Info { permanent }) => {
                notice(&format!("Song Info will be {}", if permanent { "permanently displayed." } else { "temporarily displayed." }));
                ctx.opts.borrow_mut().cfg.set("PermanentSongInfo", if permanent { "1".into() } else { "0".into() });
                if let Some(t) = &track { m.now_playing(np(t), now) }
            }
            menu::Action::Music(Music::Jump) => if jump.taking_input() { jump.close(now) } else if !maps.is_empty() {
                play(&["click-short-confirm"]);
                close_options(ctx);
                let unicode = show_unicode(&ctx.opts.borrow().cfg);
                let sets = ctx.sets.borrow();
                let by_path: std::collections::HashMap<&Path, &osm_render::select::Diff> = sets.iter().flatten().map(|d| (d.path.as_path(), d)).collect();
                let list = maps.iter().map(|e| {
                    let d = by_path.get(e.path.as_path());
                    let title = d.filter(|d| unicode && !d.artist_unicode.is_empty() && !d.title_unicode.is_empty()).map_or_else(|| e.sort_title.clone(), |d| format!("{} - {}", d.artist_unicode, d.title_unicode));
                    osm_render::jump_to::Map { sort_title: e.sort_title.clone(), title, folder: e.path.parent().map(Path::to_path_buf).unwrap_or_default(),
                        file: e.path.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned()), md5: d.map_or(String::new(), |d| d.md5.clone()), last_played: d.map_or(0, |d| d.last_played) }
                }).collect();
                let collections = std::fs::read(ctx.inst.join("collection.db")).ok().and_then(|b| osm_db::parse_collections(&b).ok()).map(|c| c.1).unwrap_or_default();
                jump.show(now, list, collections, Some(idx), w as f32 / (h as f32 / 480.0), ctx.opts.borrow().strings());
            }
            menu::Action::Music(Music::None) => {}
            menu::Action::None => {}
        }
        // the track ended (not after a user stop): a random one
        if engine.is_some() && !user_stopped && len_ms > 0.0 && song_ms > len_ms - 200.0 { back.push(idx); next_track = Some(random(idx)) }
        if first_track_at.is_some_and(|at| now >= at) { first_track_at = None; next_track = Some(idx) }
        // 800 ms after the intro's cover lifted, still in the menu, signed out and the options closed: the sign-in panel (not offline)
        ctx.no_input.set(!m.handles_input(now));
        if m.take_login_due(now) && !osm_render::bancho::offline() && !ctx.opts.borrow().is_open() && !ctx.opts.borrow().has_login() && !ctx.fading_out() { ctx.opts.borrow_mut().open_login(ctx.t0.elapsed().as_secs_f64() * 1000.0) }
        #[cfg(target_os = "wasi")]
        if m.welcome_done(now) && WEBGL_NOTICE.swap(false, Relaxed) {
            let (now, h) = (ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
            ctx.notes.borrow_mut().show_default("osmium! seems to be running under WebGL. Consider switching to a WebGPU-compatible browser for the best experience.", now, h);
        }
        if let Some(n) = next_track {
            idx = n % maps.len().max(1);
            if let Some(mut e) = engine.take() { e.stop() }
            if let Some(e) = maps.get(idx) { loader.request(&e.path, false) }
            (paused, user_stopped) = (false, false);
        }
        if let Some((t, at, _)) = loader.poll() {
            if let Some(mut e) = engine.take() { e.stop() }
            track = t;
            welcome = false;
            engine = track.as_ref().map(|t| osm_audio::Engine::start(Some(t.music.clone()), at));
            (paused, user_stopped) = (false, false);
            if let Some(t) = &track { m.now_playing(np(t), now) }
            if ctx.t0.elapsed().as_secs_f64() > 5.0 { next_bg(&mut m, now) }
        }
        // list in: shows the first seasonal background; a downloaded image fades in, an unusable one re-picks
        let ev = ctx.seasonal.borrow_mut().poll();
        match ev {
            seasonal::Event::ListIn => { let (_, img) = ctx.seasonal.borrow_mut().show(&bg_dir, m.online_bg_pending(now)); if let Some(i) = img { m.set_bg(Arc::new(i), true, now) } }
            seasonal::Event::Loaded(Some(i)) => m.set_bg(Arc::new(i), true, now),
            seasonal::Event::Loaded(None) => next_bg(&mut m, now),
            seasonal::Event::None => {}
        }
        // the options dropdown re-picks
        if seasonal_mode() != last_seasonal { last_seasonal = seasonal_mode(); next_bg(&mut m, now) }
        // the beatmap dialog's "Go to map" (the dialog outlives osu!direct): song select with that map
        if ctx.goto_set.get().is_some() && !ctx.fading_out() && !direct_next { ctx.fade_out(false) }
        let mut reenter = false;
        if ctx.faded() && std::mem::take(&mut wizard_next) {
            if let Some(t) = &track { run_offset_wizard(win, ctx, t, &mut engine, false, track_offsets.as_ref().map_or(0, |c| c.1), Some(m.bg())) }
            if !win.is_open() { return None }
            reenter = true;
        } else if ctx.faded() { if std::mem::take(&mut reload_menu) { reenter = true } else if std::mem::take(&mut direct_next) { open_direct = true } else { open_select = true } }
        let back_here = if std::mem::take(&mut open_direct) {
            // the music pauses while osu!direct is open and resumes on the way back
            let resume = engine.take().map(|mut e| { let t = e.song_time(); e.stop(); t });
            run_direct(win, ctx, &play, &sfx, bank, m.bg());
            if let (Some(t), Some(tr)) = (resume, &track) { engine = Some(osm_audio::Engine::start(Some(tr.music.clone()), t)) }
            // "Go to map" left osu!direct: on to song select
            if ctx.goto_set.get().is_some() && win.is_open() { open_select = true; continue }
            true
        } else if std::mem::take(&mut open_select) {
            loop {
                // the beatmap dialog's "Go to map": song select (again) on that set
                if let Some(set) = ctx.goto_set.take() {
                    let path = ctx.sets.borrow().iter().flatten().find(|d| d.ids[1] as u32 == set).map(|d| d.path.clone());
                    if let Some(p) = path { loader.request(&p, true); after_play = true }
                }
                // an opened replay: its map's music (kept when it is the same audio, else from the start, as stable's preview load),
                // then its ranking; Replay watches it, back goes to song select on that map
                if let Some((p, sc, offs)) = ctx.open_replay.take() {
                    let same = |t: &menu::Track| t.path.parent() == p.parent() && osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&p).unwrap_or_default())).general.get("AudioFilename") == t.bm.general.get("AudioFilename");
                    if !track.as_ref().is_some_and(same) {
                        if let Some(t) = menu::load_track(&p) { if let Some(mut e) = engine.take() { e.stop() } engine = Some(osm_audio::Engine::start(Some(t.music.clone()), 0.0)); track = Some(t) }
                    } else if let Some(t) = track.as_mut() { if let Ok(b) = std::fs::read(&p) { t.set_map(&p, osm_beatmap::parse(&osm_beatmap::decode(&b))) } }
                    if let Some(w) = saved_ranking(win, ctx, &sc, None, &p, engine.as_ref(), offs) {
                        *ctx.watch_replay.borrow_mut() = Some(w);
                        *ctx.preview.borrow_mut() = engine.take();
                        return Some(p)
                    }
                    if ctx.exiting.get() || !win.is_open() { return None }
                    // (a "Go to map" from its beatmap dialog applies first)
                    continue
                }
                // An empty library also goes through the import (it picks up finished downloads)
                if ctx.import_pending.get() || ctx.import_job.borrow().is_some() || ctx.sets.borrow().iter().all(Vec::is_empty) { run_import(win, ctx, &sfx); if !win.is_open() { return None } }
                if let Some(p) = run_select(win, ctx, &mut ctx.sets.borrow_mut(), &play, &sfx, bank, t0, &mut track, &mut engine, &mut paused, &mut loader, !std::mem::take(&mut after_play)) {
                    *ctx.preview.borrow_mut() = engine.take();
                    return Some(p)
                }
                if !ctx.reimport.take() || ctx.exiting.get() || !win.is_open() { break }
            }
            true
        } else { reenter };
        if back_here {
            if ctx.exiting.get() || !win.is_open() { return None }
            close_options(ctx);
            if lib_gen != ctx.library_gen.get() { lib_gen = ctx.library_gen.get(); maps = menu::scan_maps(&ctx.inst.join("Songs")); n_maps.set(count_maps()); set_info(&mut m) }
            if menu_skin != skin_now() { menu_skin = skin_now(); if let Some(sp) = menu::MenuSprites::load(&ctx.skin(), ctx.builtin, ctx.menu_bg.get()) { m.reskin(sp) } }
            m.reenter(t0.elapsed().as_secs_f64() * 1000.0);
            next_bg(&mut m, t0.elapsed().as_secs_f64() * 1000.0);
            ctx.fade_in();
            m.set_tip(menu_tip(ctx), t0.elapsed().as_secs_f64() * 1000.0);
            if let Some(t) = &track { m.now_playing(np(t), t0.elapsed().as_secs_f64() * 1000.0) }
            // Back: the menu continues with whatever the song select left playing
            if let Some(t) = &track { idx = maps.iter().position(|e| e.path == t.path).unwrap_or(idx) }
        }
        ctx.music_level(engine.as_ref());
        ctx.preview_hold(engine.as_ref());
        // outro: music volume follows (1 - p)^3, window opacity min(1, 3 - 3p)
        if let Some(p) = m.exit_progress(now) {
            if let Some(e) = &engine { e.music_volume((1.0 - p).powi(3)) }
            win.set_opacity((3.0 - 3.0 * p as f64).min(1.0));
            if p >= 1.0 { return None }
        }
        { let (b, bg) = (ctx.builtin, ctx.menu_bg.get()); if let Some(Some(sp)) = ctx.reskin_bg(move |s| menu::MenuSprites::load(s, b, bg)) { m.reskin(sp); menu_skin = skin_now() } }
        let mut cv = m.draw(now, (w, h), &ctx.sprites());
        // the Jump To window draws the music controls again over itself
        if jump.active() { jump.draw(&mut cv, now); if jump.taking_input() { m.draw_music_over(&mut cv, now) } }
        ctx.present(win, cv);
        // unfocused while circles! plays: the music level drops 5 per update while above 40, after the usual +2 recovery (so it hovers
        // around 38-40); it may go under the usual floor of 10. Focus back: the recovery brings it up to 100
        if welcome && !win.focused() && ctx.music_k.get() > 40.0 { ctx.music_k.set((ctx.music_k.get() - 5.0).max(0.0)) }
        ctx.limit(win);
    }
}

/// A message from an import thread: a set done (install, folder, ok), then the batch's imported sets ("Artist - Title") and failure count.
enum CopyMsg { One(osm_render::direct::Source, String, bool), Progress(osm_render::direct::Source, String, f64), Batch(Vec<String>, usize) }

/// osu!direct (stable's OnlineSelection mode) over the menu background; returns when Back / Esc / a window close faded it out.
/// The installs maps can be imported from: the osu!(stable) install (not when it is the data folder itself) and osu!(lazer)'s library
/// (only ever read).
fn import_installs(inst: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    (osm_assets::local::find_install().ok().filter(|p| canon(p) != canon(inst)), osm_db::lazer::find_data_dir())
}

fn run_direct(win: &mut Window, ctx: &Ctx, play: &dyn Fn(&[&str]), sfx: &osm_audio::Engine, bank: &osm_audio::Bank, bg: (Arc<osm_assets::Image>, f32)) {
    use osm_render::direct::{Action, Direct, Event, In};
    close_options(ctx);
    let t0 = Instant::now();
    let mut d = Direct::new(&ctx.skin(), ctx.builtin, |k| ctx.opts.borrow().l(k), Some(bg), 0.0);
    let library = || ctx.sets.borrow().iter().flatten().map(|m| m.ids[1] as u32).filter(|&s| s > 0).collect();
    d.set_library(0.0, library());
    let mut lib_gen = ctx.library_gen.get();
    let (stable, lazer) = import_installs(ctx.inst);
    // osu!(lazer)'s sets' file lists once scanned, by the folder they get
    let mut lazer_files: std::collections::HashMap<String, osm_render::direct::LazerFiles> = Default::default();
    // each listed set's "Artist - Title", for the import notification
    let mut import_titles: std::collections::HashMap<(osm_render::direct::Source, String), String> = Default::default();
    {
        use osm_render::direct::Source;
        d.set_import_sources([(Source::Stable, stable.is_some()), (Source::Lazer, lazer.is_some())].into_iter().filter(|s| s.1 && osm_render::extras::enabled()).map(|s| s.0).collect());
    }
    ctx.import_events.borrow_mut().clear();
    ctx.import_progress.borrow_mut().clear();
    // answers from the request threads: the search body, a row thumbnail, the stable install's sets, a finished stable import
    enum Got { Search(Option<String>), Thumb(u32, Option<osm_assets::Image>), BigThumb(u32, Option<osm_assets::Image>), Preview(u32, Option<PathBuf>, i32, bool),
        List(osm_render::direct::Source, Result<Vec<osm_render::direct::LocalSet>, String>, std::collections::HashMap<String, osm_render::direct::LazerFiles>) }
    let (tx, rx) = mpsc::channel::<Got>();
    ctx.fade_in();
    ctx.in_direct.set(true);
    let mut leaving = false;
    while win.is_open() {
        win.update();
        let (w, h) = win.get_size();
        if w == 0 || h == 0 { std::thread::sleep(Duration::from_millis(16)); continue }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        // the library (empty while an import runs, e.g. the start-up one) is what hides maps you have
        ctx.poll_import(win, None);
        if lib_gen != ctx.library_gen.get() { lib_gen = ctx.library_gen.get(); d.set_library(now, library()) }
        // closing the window goes back to the menu
        if win.take_close_request() && !leaving { leaving = true; ctx.fade_out(false) }
        ctx.screen.set(Screen::Direct);
        let taken = ctx.volume(win, volume::Mode::Select, sfx, bank);
        ctx.alt_enter(win);
        let keys = !taken.keys && !ctx.opts_took.get() && !leaving;
        let i = In { mouse: win.get_mouse_pos(), buttons: win.mouse_buttons(), wheel: if taken.wheel || leaving { 0.0 } else { win.wheel() }, edits: if keys { win.edits() } else { &[] },
            enter: keys && (win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter)), escape: keys && win.is_key_pressed(Key::Escape), taken: taken.mouse, leaving, chat: ctx.chat.borrow().visible() };
        d.parallax = ctx.opts.borrow().cfg.bool("MenuParallax", true);
        let (sounds, act) = d.update(now, &i, (w, h));
        play(&sounds);
        let cnow = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        for g in rx.try_iter() {
            match g {
                Got::Search(b) => d.response(now, b.as_deref()),
                Got::Thumb(s, img) => d.thumb(now, s, img),
                Got::BigThumb(s, img) => { let pv = ctx.preview_audio.borrow().as_ref().is_some_and(|p| p.0 == s); ctx.dl_panel.borrow_mut().response_thumb(cnow, s, img, pv) }
                // the preview plays while its dialog is still up
                // (a stable set's own audio starts at its preview point, none: 40 % in, as song select's preview)
                // (an import's fades in and out like song select's preview; osu!direct's plays as stable's, at once)
                Got::Preview(s, Some(path), at, fade) => if ctx.dl_panel.borrow().responding() == Some(s) {
                    if let Some(m) = osm_audio::Music::open(&path) {
                        let len = m.len_ms();
                        let start = if at >= 0 { at as f64 } else { len * 0.4 };
                        ctx.start_preview(s, m, start, len, fade);
                        ctx.dl_panel.borrow_mut().preview_started(cnow, s);
                    }
                },
                Got::Preview(_, None, _, _) => {}
                Got::List(src, sets, files) => {
                    lazer_files.extend(files);
                    for s in sets.iter().flatten() { import_titles.insert((src, s.folder.clone()), if s.map.artist.is_empty() { s.map.title.clone() } else { format!("{} - {}", s.map.artist, s.map.title) }); }
                    d.import_list(now, src, sets)
                }
            }
        }
        {
            let dl = ctx.downloads.borrow();
            d.set_downloads(now, |set| dl.progress(set));
        }
        for (src, folder, p) in ctx.import_progress.borrow_mut().drain(..) { d.import_progress(src, &folder, p) }
        for (src, folder, ok) in ctx.import_events.borrow_mut().drain(..) { d.imported(now, src, &folder, ok) }
        for folder in ctx.import_picks.borrow_mut().drain(..) { d.import_pick(now, &folder) }
        for id in ctx.import_unpicks.borrow_mut().drain(..) { if d.import_unpick(now, id) { play(&["check-off"]) } }
        *ctx.import_rows.borrow_mut() = d.import_panel_rows();
        ctx.dl_panel.borrow_mut().set_stack(cnow, d.import_panel_stack());
        for (set, ev) in ctx.dl_events.borrow_mut().drain(..) { match ev { None => d.download_started(now, set), Some(ok) => d.download_done(now, set, ok) } }
        d.set_responding(ctx.dl_panel.borrow().responding());
        // "Go to map": song select with that map
        if ctx.goto_set.get().is_some() && !leaving { leaving = true; ctx.fade_out(false) }
        for e in d.take_events() {
            let tx = tx.clone();
            match e {
                Event::Search(query) => {
                    // stable's search: the bancho server's, with the login (empty when signed out)
                    let own = osm_render::bancho::server().map(|_| {
                        let o = ctx.opts.borrow();
                        format!("{}/web/osu-search.php?u={}&h={}&{query}", osm_render::bancho::web("osu"), osm_render::leaderboard::url_encode(o.cfg.str("Username").unwrap_or("")), o.password.clone().unwrap_or_default())
                    });
                    let Some(mirror) = osm_render::direct::mirror() else {
                        std::thread::spawn(move || { let _ = tx.send(Got::Search(own.and_then(|u| osu_get(&u)).and_then(|b| String::from_utf8(b).ok()))); });
                        continue
                    };
                    let url = format!("{}?{query}", mirror.search);
                    // "Ranked (Played)" with a mirror: the signed-in server's own search, when it filters by the user's plays (its answer
                    // differs from its plain Ranked one)
                    // shortcut: else the mirror's answer, which is the plain Ranked list; needs a search source that knows the user's plays
                    let own = own.filter(|_| query.starts_with("r=7&") && osm_render::bancho::ME.read().unwrap().is_some());
                    std::thread::spawn(move || {
                        let text = |u: &str, own: bool| if own { osu_get(u) } else { http_get(u) }.and_then(|b| String::from_utf8(b).ok());
                        let filtered = own.and_then(|u| { let b = text(&u, true).filter(|b| osm_render::direct::is_result(b))?; (text(&u.replacen("&r=7&", "&r=0&", 1), true)? != b).then_some(b) });
                        let _ = tx.send(Got::Search(filtered.or_else(|| text(&url, false))));
                    });
                }
                // cached as Data/bt/<set>.jpg (stable's own cache read too)
                Event::Thumb(set) => {
                    let path = ctx.inst.join("Data").join("bt").join(format!("{set}.jpg"));
                    let stable_bt = stable.as_ref().map(|s| s.join("Data").join("bt").join(format!("{set}.jpg")));
                    std::thread::spawn(move || {
                        let bytes = std::fs::read(&path).ok().or_else(|| std::fs::read(stable_bt?).ok()).or_else(|| {
                            let b = http_get(&format!("{}/thumb/{set}.jpg", osm_render::bancho::web("b")))?;
                            let _ = std::fs::create_dir_all(path.parent()?).and_then(|_| std::fs::write(&path, &b));
                            Some(b)
                        });
                        let _ = tx.send(Got::Thumb(set, bytes.and_then(|b| osm_assets::decode_jpeg(&b))));
                    });
                }
                // the beatmap dialog, its large thumbnail and preview
                Event::Respond(m) => ctx.respond_online(cnow, m),
                Event::Download(m) => ctx.start_row_download(win, m, false, false),
                Event::ImportScan(src) => {
                    use osm_render::direct::Source;
                    let (songs, have) = (ctx.inst.join("Songs"), library());
                    let (stable, lazer) = (stable.clone(), lazer.clone());
                    std::thread::spawn(move || {
                        let got = match (src, stable, lazer) {
                            (Source::Stable, Some(st), _) => Got::List(src, Ok(osm_render::direct::scan_stable(&st, &songs, &have)), Default::default()),
                            (Source::Lazer, _, Some(lz)) => match osm_render::direct::scan_lazer(&lz, &songs, &have) {
                                Ok((sets, files)) => Got::List(src, Ok(sets), files),
                                Err(e) => { eprintln!("osu!(lazer) library at {}: {e}", lz.display()); Got::List(src, Err(e), Default::default()) }
                            },
                            _ => Got::List(src, Err("not found".into()), Default::default()),
                        };
                        let _ = tx.send(got);
                    });
                }
                // copied one by one into Songs/ (the watcher then flags them for the next import), going on after osu!direct closes
                Event::Import(src, folders) => {
                    use osm_render::direct::Source;
                    let (inst, tx) = (ctx.inst.to_path_buf(), ctx.import_chan.0.clone());
                    let jobs: Vec<(String, Option<osm_render::direct::LazerFiles>, String)> = folders.into_iter().map(|f| {
                        let (l, t) = (lazer_files.get(&f).cloned(), import_titles.get(&(src, f.clone())).cloned().unwrap_or_else(|| f.clone()));
                        (f, l, t)
                    }).collect();
                    let (stable, lazer) = (stable.clone(), lazer.clone());
                    std::thread::spawn(move || {
                        let (mut ok, mut failed) = (vec![], 0);
                        for (f, files, title) in jobs {
                            let progress = &mut |p| { let _ = tx.send(CopyMsg::Progress(src, f.clone(), p)); };
                            let r = match (src, &stable, &lazer, &files) {
                                (Source::Stable, Some(st), _, _) => osm_render::direct::copy_stable_set(&st.join("Songs").join(&f), &inst, progress),
                                (Source::Lazer, _, Some(lz), Some(files)) => osm_render::direct::copy_lazer_set(lz, files, &f, &inst, progress),
                                _ => Err(std::io::Error::other("install not found")),
                            };
                            if let Err(e) = &r { eprintln!("importing {f} from {}: {e}", src.label()) }
                            if r.is_ok() { ok.push(title) } else { failed += 1 }
                            let _ = tx.send(CopyMsg::One(src, f, r.is_ok()));
                        }
                        let _ = tx.send(CopyMsg::Batch(ok, failed));
                    });
                }
                // an install's set: the beatmap dialog, its large thumbnail (stable's cache, else the web), its own audio from the preview point
                Event::RespondLocal(src, set, collapse) => {
                    use osm_render::direct::Source;
                    let id = set.map.set_id;
                    ctx.stop_preview();
                    ctx.dl_panel.borrow_mut().respond_import(cnow, set.map.clone(), set.exists, Some(osm_render::direct::Direct::import_row_id(src, &set.folder)), collapse);
                    // the row's small thumbnail stands in until the large one is read (osmium's Data/bt cache, stable's, else the web: then cached)
                    if let Some(t) = d.import_row_thumb(id) { ctx.dl_panel.borrow_mut().response_placeholder(cnow, id, t) }
                    let own = ctx.inst.join("Data").join("bt").join(format!("{id}l.jpg"));
                    let bt = stable.as_ref().filter(|_| src == Source::Stable).map(|s| s.join("Data").join("bt").join(format!("{id}l.jpg")));
                    let tx2 = tx.clone();
                    std::thread::spawn(move || {
                        let b = std::fs::read(&own).ok().or_else(|| std::fs::read(bt?).ok()).or_else(|| {
                            let b = (id > 0).then(|| http_get(&format!("{}/thumb/{id}l.jpg", osm_render::bancho::web("b")))).flatten()?;
                            let _ = std::fs::create_dir_all(own.parent()?).and_then(|_| std::fs::write(&own, &b));
                            Some(b)
                        });
                        let _ = tx2.send(Got::BigThumb(id, b.and_then(|b| osm_assets::decode_jpeg(&b))));
                    });
                    let audio = match src {
                        Source::Stable => stable.as_ref().and_then(|st| osm_assets::find_ci_name(&st.join("Songs").join(&set.folder), &set.audio)),
                        Source::Lazer => lazer.as_ref().zip(lazer_files.get(&set.folder)).and_then(|(lz, f)| osm_render::direct::lazer_file(lz, f, &set.audio)),
                    };
                    let _ = tx.send(Got::Preview(id, audio, set.preview, true));
                }
                Event::ImportClosed => ctx.dl_panel.borrow_mut().hide_response(cnow, true),
            }
        }
        if act == Action::Back && !leaving { leaving = true; ctx.fade_out(false) }
        if leaving && ctx.faded() { break }
        if ctx.reskin() { d.reskin(&ctx.skin(), ctx.builtin) }
        ctx.present(win, d.draw(now, (w, h), &ctx.sprites()));
        ctx.limit(win);
    }
    ctx.in_direct.set(false);
    ctx.import_rows.borrow_mut().clear();
    ctx.dl_panel.borrow_mut().set_stack(0.0, vec![]);
}

/// The offset wizard needs a timed map: the current one has timing points (stable: else `Options_OffsetWizard_NotTimed`, a big centre
/// message for 3 s).
fn wizard_ready(ctx: &Ctx, track: Option<&menu::Track>, h: f32) -> bool {
    let ok = track.is_some_and(|t| !t.bm.timing_points.is_empty());
    if !ok { let s = ctx.opts.borrow().l("Options_OffsetWizard_NotTimed"); ctx.notice.borrow_mut().show(&s, 3000.0, ctx.t0.elapsed().as_secs_f64() * 1000.0, h) }
    ok
}

/// The offset wizard (stable's OptionsOffsetWizard mode) with the current song: a song select preview starts over from 0 unlooped
/// (`restart`), the menu's track carries on. `local_online`: the map's own offsets. Back / Esc / closing the window returns.
fn run_offset_wizard(win: &mut Window, ctx: &Ctx, track: &menu::Track, engine: &mut Option<osm_audio::Engine>, restart: bool, local_online: i32, bg: Option<(Arc<osm_assets::Image>, f32)>) {
    close_options(ctx);
    if restart { if let Some(mut e) = engine.take() { e.stop() } *engine = Some(osm_audio::Engine::start(Some(track.music.clone()), 0.0)) }
    let sfx = osm_audio::Engine::start(None, 0.0);
    let loc = ctx.opts.borrow().strings().clone();
    let mut wz = osm_render::offset_wizard::OffsetWizard::new(&ctx.skin(), ctx.builtin, move |k| loc.get(k).cloned().unwrap_or_else(|| k.to_string()), bg);
    ctx.fade_in();
    let (mut leaving, mut prev) = (false, 0);
    while win.is_open() {
        win.update();
        let (w, h) = win.get_size();
        if w == 0 || h == 0 { std::thread::sleep(Duration::from_millis(16)); continue }
        if win.take_close_request() && !leaving { leaving = true; ctx.fade_out(false) }
        ctx.screen.set(Screen::Wizard);
        let taken = ctx.volume(win, volume::Mode::Select, &sfx, &ctx.bank);
        ctx.alt_enter(win);
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        let offset = clock_offset(track.bm.format_version, local_online, &ctx.opts.borrow().cfg);
        let sync = engine.as_ref().and_then(|e| menu::audio_clock(&track.bm, offset, e.song_time())).map(|c| (c.time - c.offset, c.beat_len));
        let buttons = if taken.mouse || leaving { 0 } else { win.mouse_buttons() & 1 };
        let keys = !taken.keys && !ctx.opts_took.get() && !leaving;
        let n = |k| if keys { win.is_key_pressed(k) as usize + win.key_repeats(k) } else { 0 };
        let i = osm_render::offset_wizard::In { mouse: win.get_mouse_pos(), held: win.mouse_buttons(), press: buttons & !prev != 0, release: prev & !buttons != 0, wheel: if taken.wheel || leaving { 0.0 } else { win.wheel() },
            up: n(Key::ArrowUp), down: n(Key::ArrowDown), shift: win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight), escape: keys && win.is_key_pressed(Key::Escape), sync };
        prev = buttons;
        wz.offset_text = ctx.opts.borrow().cfg.num("Offset", 0.0).to_string();
        wz.parallax = ctx.opts.borrow().cfg.bool("MenuParallax", true);
        let out = wz.update(now, &i, (w, h), engine.as_ref().and_then(|e| music_beat(Some(track), Some(e))));
        if out.offset != 0 {
            let mut o = ctx.opts.borrow_mut();
            let v = (o.cfg.num("Offset", 0.0) as i32 + out.offset).clamp(-300, 300);
            o.cfg.set("Offset", v.to_string());
        }
        for s in out.sounds { let (s, pan) = ctx.ui_voice(s); if let Some(x) = ctx.bank.named(s) { sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s: x, vol: 1.0, pan }]) } }
        if out.back && !leaving { leaving = true; ctx.fade_out(false) }
        if leaving && ctx.faded() { break }
        ctx.music_level(engine.as_ref());
        if ctx.reskin() { wz.reskin(&ctx.skin(), ctx.builtin) }
        let cv = wz.draw(now, (w, h), &ctx.sprites());
        ctx.present(win, cv);
        ctx.limit(win);
    }
}

/// An account creation request's reply, for the dialog: (dialog id, check only, [username, email, password], reply).
type AccountReply = (u64, bool, [String; 3], osm_render::account::Reply);

/// osu!.db's player name, from its header only.
fn osu_db_player(inst: &Path) -> String {
    use std::io::Read;
    let mut b = vec![];
    let _ = std::fs::File::open(inst.join("osu!.db")).map(|f| f.take(4096).read_to_end(&mut b));
    osm_db::osu_db_player(&b).unwrap_or_default()
}

/// The comment server's replies (and the colour picker's), for the play.
enum CommentReply { Fetched(String), Sent, Colour([u8; 3]),
    /// no colour picker program on this system (Linux without zenity / kdialog, the browser)
    NoPicker }

/// A stable-style web form POST (multipart, its boundary, "osu!" agent); the body of a success. A failure with no body is tried twice
/// more (not after 403 / 404 / 405), like stable's web requests.
#[cfg(not(target_os = "wasi"))]
fn post_form(url: &str, fields: &[(&str, String)]) -> Option<String> {
    let t = Some(Duration::from_millis(16384));
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(t).timeout_recv_response(t).timeout_recv_body(t).timeout_send_body(t).build().into();
    let mut body = String::new();
    for (name, value) in fields { body += &format!("--{}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n", osm_render::submit::BOUNDARY) }
    body += &format!("--{}--\r\n", osm_render::submit::BOUNDARY);
    for _ in 0..3 {
        let Ok(mut r) = agent.post(url).header("User-Agent", "osu!").header("Content-Type", &format!("multipart/form-data; boundary={}", osm_render::submit::BOUNDARY)).send(body.as_bytes()) else { continue };
        let status = r.status().as_u16();
        let text = r.body_mut().read_to_string().unwrap_or_default();
        if r.status().is_success() { return Some(text) }
        if !text.is_empty() || matches!(status, 403..=405) { break }
    }
    None
}
#[cfg(target_os = "wasi")]
fn post_form(_: &str, _: &[(&str, String)]) -> Option<String> { None }

/// The system colour picker (stable's Windows colour dialog): the colour, None when cancelled; Err when there is no picker to run.
#[cfg(windows)]
fn pick_colour() -> Result<Option<[u8; 3]>, ()> {
    #[repr(C)]
    struct ChooseColor { size: u32, owner: *mut std::ffi::c_void, instance: *mut std::ffi::c_void, result: u32, custom: *mut u32, flags: u32,
        data: isize, hook: *mut std::ffi::c_void, template: *const u16 }
    #[link(name = "comdlg32")]
    extern "system" { fn ChooseColorW(c: *mut ChooseColor) -> i32; }
    let mut custom = [0x00ff_ffffu32; 16];
    let mut c = ChooseColor { size: std::mem::size_of::<ChooseColor>() as u32, owner: std::ptr::null_mut(), instance: std::ptr::null_mut(), result: 0, custom: custom.as_mut_ptr(),
        flags: 0, data: 0, hook: std::ptr::null_mut(), template: std::ptr::null() };
    // SAFETY: `c` and `custom` outlive the modal call
    Ok((unsafe { ChooseColorW(&mut c) } != 0).then(|| [c.result as u8, (c.result >> 8) as u8, (c.result >> 16) as u8]))
}
#[cfg(target_os = "macos")]
fn pick_colour() -> Result<Option<[u8; 3]>, ()> {
    // "r, g, b" in 0..65535
    let out = std::process::Command::new("osascript").args(["-e", "choose color"]).output().map_err(|_| ())?;
    let v: Vec<u32> = String::from_utf8_lossy(&out.stdout).split(',').filter_map(|x| x.trim().parse().ok()).collect();
    Ok((out.status.success() && v.len() == 3).then(|| [(v[0] / 257) as u8, (v[1] / 257) as u8, (v[2] / 257) as u8]))
}
#[cfg(not(any(windows, target_os = "macos", target_os = "wasi")))]
fn pick_colour() -> Result<Option<[u8; 3]>, ()> {
    // zenity answers "rgb(r,g,b)" (or "#rrggbb"), kdialog "#rrggbb"
    use std::process::{Command, Stdio};
    let run = |cmd: &str, args: &[&str]| Command::new(cmd).args(args).stderr(Stdio::null()).output();
    // the desktop's portal picks the dialog; the other one only when that isn't installed (a cancel is an answer)
    let tools = if portal_is_kde() { [("kdialog", &["--getcolor"][..]), ("zenity", &["--color-selection"])] } else { [("zenity", &["--color-selection"][..]), ("kdialog", &["--getcolor"])] };
    let out = tools.iter().find_map(|(cmd, args)| run(cmd, args).ok()).ok_or(())?;
    Ok(out.status.success().then(|| parse_picked_colour(String::from_utf8_lossy(&out.stdout).trim())).flatten())
}
#[cfg(target_os = "wasi")]
fn pick_colour() -> Result<Option<[u8; 3]>, ()> { Err(()) }

/// The desktop's dialogs come from KDE's portal: the backend xdg-desktop-portal would use for the file chooser (the dialog portal).
/// Its config (portals.conf(5): `<desktop>-portals.conf` for each XDG_CURRENT_DESKTOP entry, then `portals.conf`, in the user, system
/// and data dirs) lists backends; one only counts when its installed `.portal` file implements the file chooser (Hyprland's
/// `default=hyprland;gtk` gets gtk's). With no config, the portals whose `UseIn` names the desktop.
#[cfg(not(any(windows, target_os = "macos", target_os = "wasi")))]
fn portal_is_kde() -> bool {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let home = env("HOME").unwrap_or_default();
    let data: Vec<String> = std::iter::once(env("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share")))
        .chain(env("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into()).split(':').map(String::from)).collect();
    let mut dirs = vec![env("XDG_CONFIG_HOME").unwrap_or(format!("{home}/.config"))];
    dirs.extend(env("XDG_CONFIG_DIRS").unwrap_or("/etc/xdg".into()).split(':').map(String::from));
    dirs.push("/etc".into());
    dirs.extend(data.iter().cloned());
    let desktops: Vec<String> = env("XDG_CURRENT_DESKTOP").unwrap_or_default().split(':').filter(|d| !d.is_empty()).map(String::from).collect();
    let names: Vec<String> = desktops.iter().map(|d| format!("{}-portals.conf", d.to_lowercase())).chain(["portals.conf".to_string()]).collect();
    let conf = dirs.iter().flat_map(|d| names.iter().map(move |n| format!("{d}/xdg-desktop-portal/{n}"))).find_map(|f| std::fs::read_to_string(f).ok());
    let portals: Vec<(String, String)> = data.iter().filter_map(|d| std::fs::read_dir(format!("{d}/xdg-desktop-portal/portals")).ok()).flatten().flatten()
        .filter_map(|e| { let p = e.path(); Some((p.file_stem()?.to_str()?.to_string(), std::fs::read_to_string(&p).ok()?)) }).collect();
    chooser_backend(conf.as_deref(), &portals, &desktops).as_deref() == Some("kde")
}

/// The file chooser's backend: the config's `org.freedesktop.impl.portal.FileChooser` list in [preferred] (else its `default`), first
/// installed portal (name, `.portal` text) implementing the file chooser; `none` → none; `*` or no config → the first such portal whose
/// `UseIn` names one of `desktops`.
#[cfg_attr(any(windows, target_os = "macos", target_os = "wasi"), allow(dead_code))]
fn chooser_backend(conf: Option<&str>, portals: &[(String, String)], desktops: &[String]) -> Option<String> {
    const CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
    fn key<'a>(text: &'a str, k: &str) -> &'a str { text.lines().find_map(|l| l.trim().strip_prefix(k)?.trim_start().strip_prefix('=').map(str::trim)).unwrap_or("") }
    let chooses = |name: &str| portals.iter().any(|(n, t)| n == name && key(t, "Interfaces").split(';').any(|i| i.trim() == CHOOSER));
    let by_desktop = || portals.iter().find(|(n, t)| chooses(n) && key(t, "UseIn").split(';').any(|u| desktops.iter().any(|d| d.eq_ignore_ascii_case(u.trim())))).map(|p| p.0.clone());
    let Some(conf) = conf else { return by_desktop() };
    let mut section = "";
    let (mut default, mut chooser) = (None, None);
    for line in conf.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) { section = s; continue }
        let Some((k, v)) = line.split_once('=').filter(|_| section == "preferred") else { continue };
        match k.trim() { "default" => default = Some(v), CHOOSER => chooser = Some(v), _ => {} }
    }
    for name in chooser.or(default).unwrap_or("").split(';').map(str::trim).filter(|n| !n.is_empty()) {
        match name { "none" => return None, "*" => return by_desktop(), n if chooses(n) => return Some(n.to_string()), _ => {} }
    }
    None
}

/// A colour picker's answer: "rgb(r,g,b)" / "rgba(r,g,b,a)" or "#rrggbb" (also 16-bit "#rrrrggggbbbb").
#[cfg_attr(any(windows, target_os = "macos", target_os = "wasi"), allow(dead_code))]
fn parse_picked_colour(s: &str) -> Option<[u8; 3]> {
    if let Some(hex) = s.strip_prefix('#') {
        let n = hex.len() / 3;
        if !(n == 2 || n == 4) || hex.len() % 3 != 0 { return None }
        let c = |i: usize| u8::from_str_radix(&hex[i * n..i * n + 2], 16).ok();
        return Some([c(0)?, c(1)?, c(2)?]);
    }
    let inner = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb("))?.strip_suffix(')')?;
    let v: Vec<u8> = inner.split(',').take(3).filter_map(|x| x.trim().parse().ok()).collect();
    (v.len() == 3).then(|| [v[0], v[1], v[2]])
}

/// stable's registration request: POST `osu.<server>/users` (multipart, JSON accepted). A refusal's body says why; a failure with no
/// body is tried twice more (not after 403 / 404 / 405), like stable's web requests.
#[cfg(not(target_os = "wasi"))]
fn register(username: &str, email: &str, password: &str, check: bool) -> osm_render::account::Reply {
    use osm_render::account::{form, parse_refusal, Reply};
    let t = Some(Duration::from_millis(16384));
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(t).timeout_recv_response(t).timeout_recv_body(t).timeout_send_body(t).build().into();
    let url = format!("{}/users", osm_render::bancho::web("osu"));
    let body = form(username, email, password, check);
    for _ in 0..3 {
        let res = agent.post(&url).header("User-Agent", "osu!").header("Accept", "application/json")
            .header("Content-Type", &format!("multipart/form-data; boundary={}", osm_render::submit::BOUNDARY)).send(&body[..]);
        let Ok(mut r) = res else { continue };
        let status = r.status().as_u16();
        let text = r.body_mut().read_to_string().unwrap_or_default();
        if r.status().is_success() { return Reply::Done(None) }
        if !text.is_empty() { return parse_refusal(&text).map_or(Reply::Failed, Reply::Done) }
        if matches!(status, 403..=405) { break }
    }
    Reply::Failed
}
#[cfg(target_os = "wasi")]
fn register(_: &str, _: &str, _: &str, _: bool) -> osm_render::account::Reply { osm_render::account::Reply::NotSent }

/// A GET's body (`None`: any failure), up to 64 MB.
#[cfg(not(target_os = "wasi"))]
fn http_get(url: &str) -> Option<Vec<u8>> { ureq::get(url).header("User-Agent", osm_render::direct::USER_AGENT).call().ok()?.body_mut().with_config().limit(64 << 20).read_to_vec().ok() }
#[cfg(target_os = "wasi")]
fn http_get(url: &str) -> Option<Vec<u8>> { osm_render::web::get_body(url, 64 << 20) }

/// A GET as stable's web requests make it (User-Agent "osu!"), for the game's own server.
#[cfg(not(target_os = "wasi"))]
fn osu_get(url: &str) -> Option<Vec<u8>> { ureq::get(url).header("User-Agent", "osu!").call().ok()?.body_mut().with_config().limit(64 << 20).read_to_vec().ok() }
#[cfg(target_os = "wasi")]
fn osu_get(url: &str) -> Option<Vec<u8>> { http_get(url) }

/// Song select over the menu's music. `Some(map)` = play it; `None` = back (or the window closed).
#[allow(clippy::too_many_arguments)]
fn run_select(win: &mut Window, ctx: &Ctx, sets: &mut Vec<Vec<osm_render::select::Diff>>, play: &dyn Fn(&[&str]), sfx: &osm_audio::Engine, bank: &osm_audio::Bank, t0: Instant, track: &mut Option<menu::Track>, engine: &mut Option<osm_audio::Engine>, paused: &mut bool, loader: &mut Loader, random: bool) -> Option<PathBuf> {
    close_options(ctx);
    use osm_render::select::{Action, SongSelect};
    let cur = loader.want.clone().or_else(|| track.as_ref().map(|t| t.path.clone()));
    // random: any set, any of its difficulties; its preview replaces the menu music
    // stable keeps the playing beatmap and picks at random only when it isn't a Songs/ map (circles! after the intro)
    let playing = cur.as_ref().and_then(|c| sets.iter().position(|s| s.first().is_some_and(|d| d.path.parent() == c.parent())));
    // over every difficulty, like stable's beatmap list
    let pick = (random && playing.is_none() && !sets.is_empty()).then(|| {
        let mut k = random_song(sets.iter().map(Vec::len).sum(), |_| false);
        let s = sets.iter().position(|d| if k < d.len() { true } else { k -= d.len(); false }).unwrap_or(0);
        (s, k.min(sets[s].len().saturating_sub(1)))
    });
    // a map the last import added takes over (stable's song select ctor, consumed there)
    let added = ctx.last_added.take().filter(|p| sets.iter().flatten().any(|d| &d.path == p));
    let pick = if added.is_some() { None } else { pick };
    let start = pick.map(|p| p.0).or(playing).unwrap_or(0);
    let want = added.clone().or_else(|| pick.map(|p| sets[p.0][p.1].path.clone())).or(cur.clone());
    let empty = sets.iter().all(Vec::is_empty);
    let mut sel = SongSelect::new(std::mem::take(sets), &ctx.skin(), ctx.builtin, start)?;
    *ctx.lent_set_ids.borrow_mut() = Some(sel.all.iter().flatten().map(|d| d.ids[1] as u32).collect());
    sel.inst = ctx.inst.to_path_buf();
    {
        let o = ctx.opts.borrow();
        sel.thumbs = o.cfg.bool("SongSelectThumbnails", true);
        (sel.group, sel.sort) = (o.cfg.str("TreeSortMode").unwrap_or("Show_All").to_string(), o.cfg.str("TreeSortMode2").unwrap_or("Title").to_string());
        sel.username = o.cfg.str("Username").unwrap_or("").to_string();
        sel.stars_range = (o.cfg.num("DisplayStarsMinimum", 0.0), o.cfg.num("DisplayStarsMaximum", 10.0));
        sel.rank = o.cfg.str("RankType").unwrap_or("Top").to_string();
        // the play mode song select restores (`LastPlayMode`: enum name, or its number)
        let lpm = o.cfg.str("LastPlayMode").unwrap_or("Osu");
        sel.play_mode = osm_render::select::MODE_CFG.iter().position(|m| m.eq_ignore_ascii_case(lpm.trim())).map(|i| i as i32).or_else(|| lpm.trim().parse().ok().filter(|m| (0..4).contains(m))).unwrap_or(0);
        sel.loc = o.strings().clone();
    }
    // the track's local + online offsets (see `refresh_track_offset`)
    let mut track_offsets: Option<(PathBuf, i32)> = None;
    let coll_db = std::fs::read(ctx.inst.join("collection.db")).ok().and_then(|b| osm_db::parse_collections(&b).ok());
    let coll_version = coll_db.as_ref().map_or(osm_assets::game_build(), |c| c.0);
    sel.collections = coll_db.map(|c| c.1).unwrap_or_default();
    // the collection whose menu is open; the one the collections dialog asks to delete
    let (mut menu_collection, mut coll_delete): (Option<String>, Option<String>) = (None, None);
    // the leaderboard score whose management dialog is open
    let mut score_menu: Option<osm_db::Score> = None;
    sel.mods = ctx.mods.get();
    sel.enter(t0.elapsed().as_secs_f64() * 1000.0, want.as_deref(), added.is_some());
    // song select's ctor: no beatmaps = `SongSelection_NoBeatmaps` (centre, 5000 ms), the beatmap listing in the browser at
    // 2500 ms, the menu at 5000 ms. shortcut: supporters go to osu!direct instead (no login yet, so never); the check ignores the
    // half (a beatmap-manager flag count not ported), port it with that count.
    sel.no_maps = empty;
    let mut no_maps = empty.then(|| {
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        ctx.notice.borrow_mut().show(&ctx.opts.borrow().l("SongSelection_NoBeatmaps"), 5000.0, now, win.get_size().1 as f32);
        (now, false)
    });
    let mut lang_gen = ctx.opts.borrow().lang_gen;
    // a new selection's music: the random pick, or an imported map from another folder than the playing one
    let other = added.as_ref().is_some_and(|a| cur.as_ref().is_none_or(|c| c.parent() != a.parent()));
    if pick.is_some() || other {
        if let Some(mut e) = engine.take() { e.stop() }
        if let Some(d) = sel.selected() { loader.request(&d.path, true) }
        *paused = false;
    }
    // OSM_PROFILE=1 (or =<ms>): print the frames slower than 25 ms (or <ms>) with where the time went (stderr)
    let profile = std::env::var("OSM_PROFILE").ok().map(|v| Duration::from_secs_f64(v.parse::<f64>().ok().filter(|&ms| ms > 1.0).unwrap_or(25.0) / 1000.0));
    ctx.fade_in();
    // Play / Back chosen: the screen runs on without input until faded out
    let mut leaving: Option<Option<PathBuf>> = None;
    // the library after a Maintenance deletion, taken over when the screen reloads; leaving for a skin preview / the offset wizard
    let (mut reloaded, mut previewing, mut wizard): (Option<Vec<Vec<osm_render::select::Diff>>>, bool, bool) = (None, false, false);
    // a leaderboard row clicked: its ranking once the screen faded out; `watched`: leaving to watch its replay
    let (mut score_view, mut watched): (Option<usize>, bool) = (None, false);
    // preview switch (state = 0): another set's map fades the music out by 8 per update
    // (120/s here) down to 10 before its preview loads; a loaded preview starts at level 0 and the engine's restore
    // (`present`) fades it in, held at 0 until the engine's clock reaches it (the output lag). `fade_in_at`: song time the loaded preview starts at.
    let (mut switch, mut fade_in_at, mut last_now, mut last_sel): (Option<PathBuf>, Option<f64>, f64, _) = (None, None, f64::NAN, sel.selected().map(|d| d.path.clone()));
    // the mods when the mod selection opened: with Selected Mods ranking, closing it with other mods asks for the leaderboard again
    let mut mods_before: Option<i32> = None;
    // map updates' results (the map, whether its new file downloaded)
    let (up_tx, up_rx) = std::sync::mpsc::channel::<(PathBuf, bool)>();
    sel.connected = ctx.online.borrow().connected;
    sel.lb = std::mem::take(&mut *ctx.leaderboards.borrow_mut());
    sel.clock_offset = t0.duration_since(ctx.t0).as_secs_f64() * 1000.0;
    let result = loop {
        // song select shows BPM / length / pp at the player's speeds (a score's ranking opened from here sets stable's)
        { let (dt, ht) = user_rates(&ctx.opts.borrow().cfg); osm_beatmap::score::set_rates(dt, ht) }
        let f0 = Instant::now();
        win.update();
        // closing the window runs the Exit transition over song select, then quits; a close during it goes through
        if !ctx.exiting.get() && win.take_close_request() {
            if ctx.opts.borrow().cfg.bool("ConfirmExit", false) || ctx.downloading() { if !ctx.dialogs.borrow().active() { ctx.exit_prompt() } } else { play(&["!seeya"]); ctx.start_exit() }
        }
        if !win.is_open() { break None }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        let (w, h) = win.get_size();
        if w == 0 || h == 0 { std::thread::sleep(Duration::from_millis(16)); continue }
        let mut lap = vec![("input", f0.elapsed())];
        refresh_track_offset(track, sets, &mut track_offsets, &ctx.opts.borrow().cfg);
        let beat = music_beat(track.as_ref(), engine.as_ref());
        (ctx.opts.borrow_mut().beat, sel.beat) = (beat, beat);
        sel.clock = track.as_ref().zip(engine.as_ref()).and_then(|(t, e)| menu::audio_clock(&t.bm, t.offset, e.song_time())).map(|c| (c.time, c.offset, c.beat_len));
        ctx.screen.set(Screen::Select);
        let taken = ctx.volume(win, volume::Mode::Select, sfx, bank);
        // Maintenance actions run on the list song select holds; a deletion on a copy that replaces it when the screen reloads (its panels
        // index the list); the reload is stable's re-entry of the mode
        for md5 in ctx.unsubmitted.take() {
            if let Some(v) = reloaded.as_mut() { unsubmit(v, &md5); }
            for _ in 0..unsubmit(&mut sel.all, &md5) { let t = ctx.opts.borrow().l("Score_ErrorBeatmap"); ctx.notes.borrow_mut().show_default(&t, now, h as f32) }
        }
        match ctx.lib_op.take() {
            Some(LibOp::DeleteUnranked) => { let mut v = reloaded.take().unwrap_or_else(|| sel.all.clone()); ctx.run_lib_op(LibOp::DeleteUnranked, &mut v, h as f32); reloaded = Some(v) }
            Some(op) => ctx.run_lib_op(op, reloaded.as_mut().unwrap_or(&mut sel.all), h as f32),
            None => {}
        }
        if ctx.reload.take() && leaving.is_none() { ctx.reimport.set(true); leaving = Some(None); ctx.fade_out(false) }
        // the offset wizard: out of song select, which comes back afterwards (stable's callback mode)
        // the beatmap dialog's "Go to map": song select again, on that set (stable forces the mode change)
        if ctx.goto_set.get().is_some() && leaving.is_none() { ctx.reimport.set(true); leaving = Some(None); ctx.fade_out(false) }
        if ctx.offset_wizard.take() && leaving.is_none() && wizard_ready(ctx, track.as_ref(), h as f32) { wizard = true; leaving = Some(None); ctx.fade_out(false) }
        // a skin preview's play: a plain fade, not song select's play outro
        if leaving.is_none() { if let Some(p) = ctx.preview_play.take() { previewing = true; leaving = Some(Some(p)); ctx.fade_out(false) } }
        if std::mem::replace(&mut lang_gen, ctx.opts.borrow().lang_gen) != lang_gen { sel.loc = ctx.opts.borrow().strings().clone() }
        sel.parallax = ctx.opts.borrow().cfg.bool("MenuParallax", true);
        sel.unicode = show_unicode(&ctx.opts.borrow().cfg);
        // key presses go to the search box (stable keeps it focused)
        let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
        if !ctx.opts_took.get() && leaving.is_none() { for s in sel.search_input(now, win.edits()) { play(&[s]) } }
        ctx.watch_songs(win, true);
        // F5 and dropped beatmaps re-enter song select through the import; a dropped skin goes to the menu
        let dropped = win.take_dropped();
        let goto = if leaving.is_none() && !ctx.opts_took.get() && win.is_key_pressed(Key::F5) { ctx.import_pending.set(true); ctx.full_import.set(true); Goto::Select } else { ctx.open_files_in(win, &dropped, Screen::Select, Some(&sel.all)) };
        if goto != Goto::Stay && leaving.is_none() { ctx.reimport.set(goto == Goto::Select); leaving = Some(None); ctx.fade_out(false) }
        let mut keys = vec![];
        for (k, c) in [(Key::ArrowLeft, 'l'), (Key::ArrowRight, 'r'), (Key::Enter, '\n'), (Key::NumpadEnter, '\n'), (Key::Escape, '\x1b'), (Key::F1, '\u{F001}'), (Key::F2, '\u{F002}'), (Key::F3, '\u{F003}')] { if win.is_key_pressed(k) { keys.push(c) } }
        // Ctrl+1..4: switch play mode (first press only)
        if ctrl { for (k, c) in [(Key::Digit1, '\u{F011}'), (Key::Digit2, '\u{F012}'), (Key::Digit3, '\u{F013}'), (Key::Digit4, '\u{F014}')] { if win.is_key_pressed(k) { keys.push(c) } } }
        // stable's carousel moves on every OS key repeat of Up/Down and PageUp/PageDown (the other keys act on the first press only)
        for (k, c) in [(Key::ArrowUp, 'u'), (Key::ArrowDown, 'd'), (Key::PageUp, 'U'), (Key::PageDown, 'D')] { for _ in 0..win.is_key_pressed(k) as usize + win.key_repeats(k) { keys.push(c) } }
        // arrows the volume overlay used are not song-select navigation
        if taken.keys { keys.retain(|c| !"udlr".contains(*c)) }
        if ctx.alt_enter(win) { keys.retain(|&c| c != '\n') }
        if ctx.opts_took.get() || leaving.is_some() { keys.clear() }
        sel.mods = ctx.mods.get();
        if mods_before.is_some() && !ctx.mod_select.borrow().active() && mods_before.take() != Some(sel.mods) && sel.rank == "SelectedMod" {
            sel.refresh_scores(now, true)
        }
        // a map played in mania: the scroll speed top right; Ctrl + Plus / Minus (or the speed bindings) change it
        let mania_map = sel.selected().filter(|d| d.app_mode == 3).map(|d| d.path.clone());
        sel.speed_label = mania_map.as_ref().map_or_else(String::new, |p| {
            let mut speed = map_mania_speed(ctx, sets, p);
            if ctrl && !taken.keys && !ctx.opts_took.get() && leaving.is_none() {
                let (inc, dec) = { let b = &ctx.opts.borrow().binds; (b.key(MANIA_FASTER), b.key(MANIA_SLOWER)) };
                let d = if win.is_xna_pressed("OemPlus") || win.is_xna_pressed(inc) { 1 } else if win.is_xna_pressed("OemMinus") || win.is_xna_pressed(dec) { -1 } else { 0 };
                if d != 0 {
                    speed = (speed + d).clamp(1, 40);
                    ctx.opts.borrow_mut().cfg.set("ManiaSpeed", speed.to_string());
                    if ctx.opts.borrow().cfg.bool("UsePerBeatmapManiaSpeed", false) { if let Some(d) = sets.iter_mut().flatten().find(|d| &d.path == p) { d.mania_speed = speed as u8 } }
                    let msg = ctx.opts.borrow().l("ConfigMania_OsuManiaSpeedSet").replace("{0}", &mania_speed_text(ctx, speed));
                    ctx.notice.borrow_mut().show(&msg, 1750.0, now, h as f32);
                }
            }
            mania_speed_text(ctx, speed)
        });
        sel.shift = win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight);
        // Shift+Delete: the delete prompt
        if sel.shift && win.is_key_pressed(Key::Delete) && !ctx.opts_took.get() && leaving.is_none() { if let Some(d) = delete_options(ctx, &sel) { ctx.dialogs.borrow_mut().show(d) } }
        sel.leaving = leaving.is_some();
        // no beatmaps: stable's screen never took input (its input flag is only set once it initialises, which it doesn't)
        if sel.no_maps { keys.clear() }
        // online leaderboards: the connection, supporter status and friends; the replies and avatars that arrived
        // (connecting asks for the leaderboard again, like stable's connect handler)
        let was = std::mem::replace(&mut sel.connected, ctx.online.borrow().connected);
        if sel.connected && !was { sel.refresh_scores(now, false) }
        for map in ctx.submitted.take() { sel.score_submitted(now, &map) }
        sel.supporter = sel.connected && osm_render::bancho::ME.read().ok().is_some_and(|m| m.as_ref().is_some_and(|m| m.privileges & 4 != 0));
        if sel.friends != *ctx.chat.borrow().friends() { sel.friends = ctx.chat.borrow().friends().clone() }
        for got in ctx.lb_chan.1.try_iter() {
            match got {
                LbGot::Scores(token, body) => { let (ok, msg) = sel.online_scores(now, token, body.as_deref()); ctx.leaderboard_messages(ok, msg, h as f32) }
                LbGot::Avatar(id, img) => sel.avatar(now, id, img),
            }
        }
        sel.outside = !win.mouse_inside();
        let (sounds, action) = sel.update(now, win.get_mouse_pos(), win.mouse_buttons(), if taken.wheel || leaving.is_some() || sel.no_maps { 0.0 } else { win.wheel() }, &keys, (w, h), taken.mouse || sel.no_maps);
        if let Some((token, query)) = sel.score_request.take() { ctx.send_scores_request(token, &query) }
        for id in sel.avatar_requests.drain(..) {
            let (tx, url) = (ctx.lb_chan.0.clone(), format!("{}/{id}", osm_render::bancho::web("a")));
            std::thread::spawn(move || { let _ = tx.send(LbGot::Avatar(id, http_get(&url).and_then(|b| osm_assets::decode_any(&b)))); });
        }
        // a hovered leaderboard row's tooltip
        if let Some(t) = sel.score_tooltip() { ctx.tip.borrow_mut().set(Some(&t), ctx.t0.elapsed().as_secs_f64() * 1000.0) }
        // the carousel's menuclicks (hover, keyboard cursor, roll) are stable's UI sound call: one shared 50 ms gate, none while inactive
        let sounds: Vec<&str> = sounds.into_iter().filter(|s| *s != "menuclick" || ctx.ui_sound()).collect();
        lap.push(("update", f0.elapsed()));
        let dt = if last_now.is_nan() { 0.0 } else { now - last_now };
        last_now = now;
        // grouping / sort picked in the screen: into the cfg
        for (k, v) in [("TreeSortMode", &sel.group), ("TreeSortMode2", &sel.sort), ("RankType", &sel.rank)] { if ctx.opts.borrow().cfg.str(k) != Some(v.as_str()) { ctx.opts.borrow_mut().cfg.set(k, v.clone()) } }
        // (a right click selects a set and opens its options in one frame; sets are folders, a regroup moves them around)
        let now_sel = sel.selected().map(|d| d.path.clone());
        let same_set = now_sel.as_ref().zip(last_sel.as_ref()).is_some_and(|(a, b)| a.parent() == b.parent());
        if action == Action::Preview || action == Action::Options && !same_set { switch = now_sel.clone() }
        // (not for the roll's silent selections: no preview call, is in the skipped change block)
        else if now_sel != last_sel && same_set && !sel.rolling() {
            // same set, other difficulty: stable keeps the track only when the AudioFilename matches too; another file loads at once
            // (no fade-out) and fades in from its preview point
            let audio = |bm: &osm_beatmap::Beatmap| bm.general.get("AudioFilename").cloned();
            // shortcut: parses the whole .osu on the game thread (a hitch on huge maps), move to the loader if it shows
            let new_bm = now_sel.as_deref().and_then(|p| std::fs::read(p).ok()).map(|b| osm_beatmap::parse(&osm_beatmap::decode(&b)));
            let same_audio = track.as_ref().zip(new_bm.as_ref()).is_some_and(|(t, bm)| t.path.parent() == now_sel.as_deref().and_then(Path::parent) && audio(&t.bm) == audio(bm));
            if let (Some(p), false) = (now_sel.as_ref(), same_audio) {
                if let Some(mut e) = engine.take() { e.stop() }
                loader.request(p, true);
                (switch, *paused) = (None, false);
            }
            // the same audio continues (now timed by the new map) and cuts the level to a third (before 98 % of the track)
            else if let (Some(t), Some(p), Some(bm)) = (track.as_mut(), now_sel.as_ref(), new_bm) { t.set_map(p, bm) }
            if let (true, Some(e), Some(t)) = (same_audio, engine.as_ref(), track.as_ref()) { if !*paused && e.song_time() / t.music.len_ms() < 0.98 { ctx.music_k.set((ctx.music_k.get() / 3.0).floor().max(10.0)) } }
        }
        last_sel = now_sel;
        if let Some(p) = switch.clone() {
            let k = (ctx.music_k.get() - 8.0 * 0.12 * dt).max(10.0);
            ctx.music_k.set(k);
            // nothing audible to fade: load at once (stable loads when the music is stopped)
            if k <= 10.0 || engine.is_none() || *paused {
                if let Some(mut e) = engine.take() { e.stop() }
                loader.request(&p, true);
                (switch, *paused) = (None, false);
            }
        }
        if let Some((t, at, resumed)) = loader.poll() {
            if let Some(mut e) = engine.take() { e.stop() }
            *track = t;
            *engine = track.as_ref().map(|t| osm_audio::Engine::start(Some(t.music.clone()), at));
            *paused = false;
            // the play's music continuing: the level drops to a third and fades back in, else it fades in from silence
            if resumed { ctx.music_k.set((ctx.music_k.get() / 3.0).floor().max(10.0)) } else { fade_in_at = Some(at); ctx.music_k.set(0.0) }
        }
        if let (Some(at), Some(e)) = (fade_in_at, engine.as_ref()) { if e.song_time() < at { ctx.music_k.set(0.0) } else { fade_in_at = None } }
        // starting the map ("menuhit") leaves this screen, whose `sfx` stops when dropped: play it on the engine that outlives screens
        if action == Action::Play { ctx.ui_sfx.hits(sounds.iter().map(|s| ctx.ui_voice(s)).filter_map(|(s, pan)| Some((bank.named(s)?, pan))).map(|(s, pan)| osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan }).collect()) } else { play(&sounds) }
        if let Some(s) = sel.notice.take() { ctx.notice.borrow_mut().show(&s, 5000.0, now, h as f32) }
        for (s, colour, ms) in sel.notify.drain(..) { ctx.notes.borrow_mut().show(&s, colour, ms, None, now, h as f32) }
        // a collection header's menu: "{name}\nWhat do you want to do with this collection?", Delete / Cancel
        if let Some(name) = sel.collection_menu.take() {
            let o = ctx.opts.borrow();
            use osm_render::dialog::{Dialog, GRAY, ORANGE_RED};
            ctx.dialogs.borrow_mut().show(Dialog::new(o.l("SongSelection_ThisCollection").replace("{0}", &name)).opt(o.l("SongSelection_Delete"), ORANGE_RED, Some("delete-collection")).opt(o.l("General_Cancel"), GRAY, None));
            menu_collection = Some(name);
        }
        // an update's download ended: the new file replaces the map's (stable's ReplaceWithUpdate), which reads again; the leaderboard
        // is asked for again either way
        for (path, ok) in up_rx.try_iter() {
            let tmp = update_tmp(&path);
            let fresh = ok.then(|| std::fs::remove_file(&path).and_then(|_| std::fs::rename(&tmp, &path)).ok()).flatten()
                .and_then(|_| osm_render::select::read_diff(ctx.inst, &path, None));
            if sel.update_finished(now, &path, fresh) { save_collections(ctx, coll_version, &sel.collections, h as f32) }
            // the watcher comes back once the file events have passed
            let until = ctx.t0.elapsed().as_secs_f64() * 1000.0 + 2000.0;
            for m in ctx.watch_mute.borrow_mut().iter_mut().filter(|m| Some(m.0.as_path()) == path.parent()) { m.1 = until }
        }
        match ctx.dialog_pick.take() {
            Some("exit") => { play(&["!seeya"]); ctx.start_exit() }
            Some("update-map") => start_map_update(ctx, &mut sel, &up_tx, now),
            Some("forum-listing") => if let Some(d) = sel.selected() { open_url(&format!("{}/beatmaps/{}", osm_render::bancho::web("osu"), d.ids[0])) },
            Some("forum-topic") => if let Some(d) = sel.selected() { open_url(&format!("{}/beatmapsets/{}/discussion/{}", osm_render::bancho::web("osu"), d.ids[1], d.ids[0])) },
            // the score management dialog: Delete score drops it from scores.db (its replay file stays) and the list reloads; Export
            // replay writes its replay file to Replays/
            Some("score-delete") => if let Some(sc) = score_menu.take() {
                let path = ctx.inst.join("scores.db");
                if let Some(out) = std::fs::read(&path).ok().and_then(|b| osm_db::remove_score(&b, &sc.beatmap_md5, &sc).ok().flatten()) {
                    let tmp = path.with_extension("db.tmp");
                    if let Err(e) = std::fs::write(&tmp, out).and_then(|_| std::fs::rename(&tmp, &path)) { eprintln!("osmium: couldn't delete the score: {e}") }
                }
                sel.reload_scores(now);
            },
            Some("score-export") => if let Some(sc) = score_menu.take() {
                let title = sel.selected().map(|d| osm_render::replay_overlay::display_title(&d.artist, &d.title, &d.version, &d.path.file_name().unwrap_or_default().to_string_lossy())).unwrap_or_default();
                ctx.export_saved(&scores::replay_path(ctx.inst, &sc.beatmap_md5, sc.timestamp_ticks), &sc, &title, h as f32);
            },
            Some("delete-collection") => if let Some(name) = menu_collection.take() {
                sel.delete_collection(now, &name);
                save_collections(ctx, coll_version, &sel.collections, h as f32);
            }
            // the collections dialog's delete prompt: either way a new dialog opens (Esc on the prompt opens none)
            Some(id @ ("coll-delete-yes" | "coll-delete-no")) => {
                let mut cd = ctx.collections.borrow_mut();
                if let Some(name) = coll_delete.take().filter(|_| id == "coll-delete-yes") { cd.remove(&name) }
                cd.reopen(now);
            }
            Some(id) if beatmap_option(ctx, &mut sel, id, h as f32, &mut || { if let Some(mut e) = engine.take() { e.stop() } *track = None }) => {
                switch = sel.selected().map(|d| d.path.clone());
            }
            _ => {}
        }
        let events = ctx.collections.borrow_mut().take_events();
        for e in events {
            use osm_render::collections::Event;
            match e {
                Event::Changed => { sel.collections = ctx.collections.borrow().collections.clone(); save_collections(ctx, coll_version, &sel.collections, h as f32) }
                Event::Notice(t) => ctx.notice.borrow_mut().show(&t, 1500.0, now, h as f32),
                Event::AskDelete(name) => {
                    let o = ctx.opts.borrow();
                    use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
                    ctx.dialogs.borrow_mut().show(Dialog::new(o.l("CollectionDialog_ConfirmDeleteCollection").replace("{0}", &name))
                        .opt(o.l("General_Confirm"), YELLOW_GREEN, Some("coll-delete-yes")).opt(o.l("General_Cancel"), ORANGE_RED, Some("coll-delete-no")));
                    coll_delete = Some(name);
                }
                Event::Closed => sel.reload_collections(now),
            }
        }
        match action {
            Action::Options => if let Some(d) = sel.selected() { ctx.dialogs.borrow_mut().show(beatmap_options(ctx, d)) }
            Action::NotImplemented => ctx.not_implemented(h as f32),
            Action::User => ctx.user_panel(false),
            // the new mode is kept for next time, and mods it doesn't allow are dropped (taiko / catch: SpunOut, Autopilot;
            // mania: also Relax)
            Action::ModeChanged => {
                ctx.opts.borrow_mut().cfg.set("LastPlayMode", osm_render::select::MODE_CFG[sel.play_mode as usize].into());
                ctx.mods.set(osm_render::modselect::normalize_in(ctx.mods.get(), 0, sel.play_mode));
            }
            // the update icon (stable's update check): a map you made asks first, as the update replaces your local changes
            Action::UpdateMap => if let Some(d) = sel.selected() {
                let o = ctx.opts.borrow();
                if o.cfg.str("Username").is_some_and(|u| u == d.creator) {
                    use osm_render::dialog::{Dialog, GRAY, ORANGE_RED};
                    ctx.dialogs.borrow_mut().show(Dialog::new(o.l("SongSelection_WarningDestroyChanges")).opt(o.l("SongSelection_DiscardLocalChanges"), ORANGE_RED, Some("update-map"))
                        .opt(o.l("SongSelection_KeepLocalChanges"), GRAY, None));
                } else { drop(o); start_map_update(ctx, &mut sel, &up_tx, now) }
            },
            // the forum button: the map's listing / scores page or its modding discussion, in the browser
            Action::Forum => {
                use osm_render::dialog::{Dialog, GRAY, ORANGE_RED, YELLOW_GREEN};
                let o = ctx.opts.borrow();
                ctx.dialogs.borrow_mut().show(Dialog::new(o.l("SongSelection_OpenOptions")).opt(o.l("SongSelection_ListingScores"), ORANGE_RED, Some("forum-listing"))
                    .opt(o.l("SongSelection_Topic"), YELLOW_GREEN, Some("forum-topic")).opt(o.l("General_Cancel"), GRAY, None));
            }
            Action::Mods => {
                let mut m = ctx.mods.get();
                // on the clock it is updated and drawn with (`ctx.t0`, not the menu's `t0`), or its fade-in is already over
                // mania's multiplier weighs the key count against the selected map's own
                let mania_map = sel.selected().map(|d| (d.mode == 3, if d.mode == 3 { d.cs.round_ties_even() as usize } else {
                    osm_beatmap::mania::convert_keys_from((d.sliders + d.spinners) as i32, (d.circles + d.sliders + d.spinners) as i32, d.cs as f32, d.od as f32) }));
                mods_before = Some(m);
                ctx.mod_select.borrow_mut().show_for(ctx.t0.elapsed().as_secs_f64() * 1000.0, &mut m, win.mouse_buttons(), ctx.opts.borrow().l("ModSelection_Title"), sel.play_mode, mania_map);
                ctx.mods.set(m);
            }
            // no fade: the player starts at once over the song select's outro (`ChangeMode(Play, false, 1000)`)
            Action::Play => if let Some(p) = sel.selected().map(|d| d.path.clone()) { sel.start_play(now); break Some(p) }
            Action::Back => { leaving = Some(None); ctx.fade_out(false) }
            Action::Score(k) if leaving.is_none() => { score_view = Some(k); leaving = Some(None); ctx.fade_out(false) }
            Action::ScoreMenu(k) => if let Some(sc) = sel.score(k).cloned() {
                use osm_render::dialog::{Dialog, GRAY, YELLOW_GREEN};
                let o = ctx.opts.borrow();
                ctx.dialogs.borrow_mut().show(Dialog::new(o.l("ScoreDialog_ScoreManagement")).opt(o.l("ScoreDialog_DeleteScore"), YELLOW_GREEN, Some("score-delete"))
                    .opt(o.l("ScoreDialog_ExportReplay"), [173, 216, 230], Some("score-export")).opt(o.l("General_Close"), GRAY, None));
                score_menu = Some(sc);
            },
            _ => {}
        }
        if let Some((t, opened)) = no_maps.as_mut() {
            if now - *t >= 2500.0 && !std::mem::replace(opened, true) { open_url(&format!("{}/?p=beatmaplist", osm_render::bancho::web("osu"))) }
            if now - *t >= 5000.0 && leaving.is_none() { leaving = Some(None); ctx.fade_out(false) }
        }
        if ctx.faded() {
            // the score's ranking; back from it, song select starts over (the caller runs it again)
            if let Some(k) = score_view.take() {
                let (sc, path, offs) = (sel.score(k).cloned(), sel.selected().map(|d| d.path.clone()), sel.selected().map_or(0, |d| d.offsets.0 + d.offsets.1));
                if let (Some(sc), Some(path)) = (sc, path) {
                    if let Some(w) = saved_ranking(win, ctx, &sc, sel.score_online(k), &path, engine.as_ref(), offs) { *ctx.watch_replay.borrow_mut() = Some(w); watched = true; break Some(path) }
                }
                ctx.reimport.set(true);
                break None;
            }
            if std::mem::take(&mut wizard) {
                // the wizard shows the menu's background, not the map's
                let bg = SkinLookup { builtin: &[], ..ctx.skin() }.find("menu-background.jpg").filter(|_| osm_render::extras::supporter_skin()).map(|f| Arc::new(f.img))
                    .or_else(|| menu::MenuSprites::builtin_bg(ctx.builtin, ctx.menu_bg.get().max(1)).map(Arc::new));
                if let Some(t) = track.as_ref() { run_offset_wizard(win, ctx, t, engine, true, track_offsets.as_ref().map_or(0, |c| c.1), bg.map(|b| (b, 0.4))) }
                *paused = false;
                ctx.reimport.set(true);
            }
            if let Some(r) = leaving.take() { break r }
            if ctx.exiting.get() { break None }
        }
        // the preview loops from its preview point
        if let (Some(e), Some(t)) = (engine.as_mut(), track.as_ref()) {
            if e.song_time() > t.music.len_ms() - 200.0 { e.stop(); *engine = Some(osm_audio::Engine::start(Some(t.music.clone()), t.preview_ms)) }
        }
        ctx.music_level(engine.as_ref());
        ctx.preview_hold(engine.as_ref());
        lap.push(("audio", f0.elapsed()));
        { let b = ctx.builtin; if let Some(p) = ctx.reskin_bg(move |s| SongSelect::load_skin(s, b)) { sel.apply_skin(p) } }
        // ctx.t0 clock -> this screen's t0 clock (NaN stays NaN)
        sel.exit_at = ctx.exit_at.get() - t0.duration_since(ctx.t0).as_secs_f64() * 1000.0;
        let cv = sel.draw(now, (w, h), &ctx.sprites());
        // missing panel thumbnails (stable's web sprite: b.ppy.sh/thumb/<set>l.jpg into Data/bt); renamed into place so a partial file is never read
        for (set, path) in sel.thumb_requests.drain(..) {
            std::thread::spawn(move || {
                let b = http_get(&format!("{}/thumb/{set}l.jpg", osm_render::bancho::web("b")))?;
                let tmp = path.with_extension("part");
                std::fs::create_dir_all(path.parent()?).and_then(|_| std::fs::write(&tmp, b)).and_then(|_| std::fs::rename(&tmp, &path)).ok()
            });
        }
        // while the beatmap-change flash shows and no transition runs, song select forces the bloom renderer on, whatever the Shaders
        // option: mag 0.004, additive, alpha = flash / 1.18
        let flash = sel.flash(now);
        if flash > 0.0 && ctx.fade.get().1 == Fade::Idle { ctx.bloom.set(Some((0.004, flash / 1.18))) }
        lap.push(("draw", f0.elapsed()));
        ctx.present(win, cv);
        ctx.save_due(&sel.all);
        lap.push(("present", f0.elapsed()));
        if profile.is_some_and(|t| f0.elapsed() > t) {
            let mut prev = Duration::ZERO;
            eprintln!("slow frame {:.1} ms ({action:?}): {}", f0.elapsed().as_secs_f64() * 1e3,
                lap.iter().map(|(n, t)| { let d = *t - prev; prev = *t; format!("{n} {:.1}", d.as_secs_f64() * 1e3) }).collect::<Vec<_>>().join(", "));
        }
        ctx.limit(win);
    };
    *ctx.leaderboards.borrow_mut() = std::mem::take(&mut sel.lb);
    *ctx.lent_set_ids.borrow_mut() = None;
    if result.is_some() && !previewing && !watched {
        *sets = reloaded.unwrap_or_else(|| sel.all.clone());
        *ctx.outro.borrow_mut() = Some((sel, t0));
    } else { *sets = reloaded.unwrap_or_else(|| std::mem::take(&mut sel.all)) }
    result
}

/// The beatmapset's name: "Artist - Title", just the title without an artist, the .osu file
/// name without either. No difficulty: "… [Version]" is built separately.
/// cfg ShowUnicode; on by default when the language is Chinese, Japanese or Korean.
fn show_unicode(cfg: &options::Cfg) -> bool { cfg.bool("ShowUnicode", matches!(cfg.str("Language"), Some("zh" | "ja" | "ko"))) }

/// DetectPerformanceIssues (`BackgroundAppDetector`): while allowed (the option on, not playing; shared flag) the process list is checked
/// every 5 minutes for apps known to hurt performance (f.lux, process "flux"); each is reported once on the channel, then the scan ends.
fn start_perf_scan(on: bool) -> (Arc<AtomicBool>, mpsc::Receiver<&'static str>) {
    let allowed = Arc::new(AtomicBool::new(on));
    let (tx, rx) = mpsc::channel();
    let a = allowed.clone();
    std::thread::spawn(move || loop {
        if !a.load(Relaxed) { std::thread::sleep(Duration::from_secs(1)); continue }
        if process_names().iter().any(|n| n == "flux") { let _ = tx.send("f.lux"); return }
        std::thread::sleep(Duration::from_secs(300));
    });
    (allowed, rx)
}

/// Running processes' names (as .NET's `Process.ProcessName`: the executable without its extension).
fn process_names() -> Vec<String> {
    #[cfg(target_os = "linux")]
    { std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok()).map(|n| n.trim_end().to_string()).collect() }
    #[cfg(windows)]
    {
        let out = osm_assets::command("tasklist").args(["/FO", "CSV", "/NH"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        out.lines().filter_map(|l| l.split('"').nth(1)).map(|n| n.strip_suffix(".exe").or_else(|| n.strip_suffix(".EXE")).unwrap_or(n).to_string()).collect()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let out = osm_assets::command("ps").args(["-axco", "comm"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        out.lines().skip(1).map(|l| l.trim().to_string()).collect()
    }
}

/// `GameBase.OpenFolder`: the folder in the file manager.
fn open_folder(dir: &Path) { open_url(&dir.to_string_lossy()) }

/// The folder and everything in it made writable for you (stable's elevated helper clears read-only flags; its access rules for
/// every user are Windows-only).
fn allow_user_writes(dir: &Path) {
    let Ok(m) = std::fs::symlink_metadata(dir) else { return };
    if m.file_type().is_symlink() { return }
    let mut p = m.permissions();
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; p.set_mode(p.mode() | if m.is_dir() { 0o700 } else { 0o600 }) }
    #[cfg(not(unix))] { #[allow(clippy::permissions_set_readonly_false)] p.set_readonly(false) }
    let _ = std::fs::set_permissions(dir, p);
    if m.is_dir() { for e in std::fs::read_dir(dir).into_iter().flatten().flatten() { allow_user_writes(&e.path()) } }
}

/// osu!.db with the session's library changes, saved whole like stable's: each map's played flag, mania scroll speed, grades and star
/// ratings, maps the file doesn't list added in file-name order (a new file when there is none, `player` its user), entries in
/// `deleted` folders (and deleted .osu files) left out, the folder count lowered by the folders.
fn save_db(inst: &Path, sets: &[Vec<osm_render::select::Diff>], deleted: &[PathBuf], player: &str) -> std::io::Result<()> {
    let path = inst.join("osu!.db");
    let b = match std::fs::read(&path) { Ok(b) => b, Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![], Err(e) => return Err(e) };
    let db = if b.is_empty() { osm_db::OsuDb { account_unlocked: true, player: player.to_string(), ..Default::default() } } else { osm_db::parse_osu_db(&b)? };
    let name = |p: &Path| p.file_name().map(|f| f.to_string_lossy().to_lowercase());
    let key = |d: &osm_render::select::Diff| Some((name(d.path.parent()?)?, name(&d.path)?));
    let by: std::collections::HashMap<(String, String), &osm_render::select::Diff> = sets.iter().flatten().filter_map(|d| Some((key(d)?, d))).collect();
    let is_map = |p: &&PathBuf| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("osu"));
    let gone: std::collections::HashSet<String> = deleted.iter().filter(|p| !is_map(p)).filter_map(|p| name(p)).collect();
    let gone_maps: std::collections::HashSet<(String, String)> = deleted.iter().filter(is_map).filter_map(|p| Some((name(p.parent()?)?, name(p)?))).collect();
    let removed = gone.iter().filter(|g| db.beatmaps.iter().any(|e| e.folder.to_lowercase() == **g)).count() as i32;
    let is_gone = |k: &(String, String)| gone.contains(&k.0) || gone_maps.contains(k);
    let mut list: Vec<osm_db::Entry> = db.beatmaps.iter().filter_map(|e| {
        let k = (e.folder.to_lowercase(), e.osu_file.to_lowercase());
        if is_gone(&k) { return None }
        // an updated map: its entry is made again from the new file, keeping the per-map settings stable keeps
        if let Some(mut n) = by.get(&k).filter(|d| d.reread).and_then(|d| new_db_entry(d)) {
            (n.osz2, n.last_checked, n.folder, n.osu_file) = (e.osz2, e.last_checked, e.folder.clone(), e.osu_file.clone());
            return Some(osm_db::Entry::New(Box::new(n)));
        }
        Some(osm_db::Entry::Kept(e, match by.get(&k) {
            None => osm_db::EntryPatch { unplayed: e.unplayed, visual: [e.ignore_sound, e.ignore_skin, e.disable_storyboard, e.disable_video, e.visual_override], mania_scroll_speed: e.mania_scroll_speed, grades: e.grades, star_ratings: e.star_ratings.clone(), online: None },
            // ratings calculated this session replace the file's
            Some(d) => osm_db::EntryPatch { unplayed: !d.played, visual: d.db_visual, mania_scroll_speed: d.mania_speed, grades: d.grades,
                star_ratings: std::array::from_fn(|m| if d.mod_stars_by[m].is_empty() { e.star_ratings[m].clone() } else { d.mod_stars_by[m].clone() }),
                // what a leaderboard reply told the map this session
                online: d.replied.then(|| osm_db::OnlineInfo { ranked_status: d.status, beatmap_id: d.ids[0], set_id: d.ids[1], local_offset: d.offsets.0 as i16,
                    online_offset: d.offsets.1 as i16, title_font: d.title_font.clone() }) },
        }))
    }).collect();
    let known: std::collections::HashSet<(String, String)> = db.beatmaps.iter().map(|e| (e.folder.to_lowercase(), e.osu_file.to_lowercase())).collect();
    for d in sets.iter().flatten() {
        let Some(k) = key(d) else { continue };
        if known.contains(&k) || is_gone(&k) { continue }
        let Some(e) = new_db_entry(d) else { continue };
        // stable's list stays sorted by .osu file name (binary-search insert)
        let file = |x: &osm_db::Entry| match x { osm_db::Entry::Kept(e, _) => e.osu_file.clone(), osm_db::Entry::New(e) => e.osu_file.clone() };
        let at = list.partition_point(|x| osm_render::select::cmp_text(&file(x), &e.osu_file).is_le());
        list.insert(at, osm_db::Entry::New(Box::new(e)));
    }
    // a new database: Songs' folder + file count, as stable stores it after its first import
    let folders = if b.is_empty() { std::fs::read_dir(inst.join("Songs")).map_or(0, |r| r.count() as i32) } else { db.folder_count - removed };
    let out = osm_db::patch_osu_db(&b, &db, &list, folders);
    if out == b { return Ok(()) }
    let tmp = inst.join("osu!.db.tmp");
    std::fs::write(&tmp, out).and_then(|_| std::fs::rename(&tmp, &path))
}

/// The osu!.db entry stable makes for a map it finds in Songs (its header pass), with the session's grades, ratings and flags.
fn new_db_entry(d: &osm_render::select::Diff) -> Option<osm_db::BeatmapEntry> {
    let bytes = std::fs::read(&d.path).ok()?;
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&bytes));
    let general = |k: &str| bm.general.get(k).map(|v| v.trim().to_string());
    let modified = std::fs::metadata(&d.path).and_then(|m| m.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    let count = |k: usize| bm.header_counts[k].clamp(0, u16::MAX as i32) as u16 as i16;
    Some(osm_db::BeatmapEntry {
        artist: d.artist.clone(), artist_unicode: d.artist_unicode.clone(), title: d.title.clone(), title_unicode: d.title_unicode.clone(),
        creator: d.creator.clone(), version: d.version.clone(), audio_file: general("AudioFilename").unwrap_or_default(),
        md5: osm_render::bancho::md5_hex(&bytes), osu_file: d.path.file_name()?.to_string_lossy().into_owned(), ranked_status: d.status,
        circles: count(0), sliders: count(1), spinners: count(2),
        // UTC .NET ticks
        last_modified: 621_355_968_000_000_000 + modified.as_nanos() as i64 / 100,
        ar: d.ar as f32, cs: d.cs as f32, hp: d.hp as f32, od: d.od as f32, slider_velocity: bm.difficulty.get("SliderMultiplier").copied().unwrap_or(1.4),
        star_ratings: d.mod_stars_by.clone(), drain_time: bm.drain_length, total_time: bm.total_length,
        preview_time: general("PreviewTime").and_then(|v| v.parse().ok()).unwrap_or(-1),
        // only the uninherited points (stable's `TimingPoints`)
        timing_points: bm.timing_points.iter().filter(|t| t.uninherited).map(|t| osm_db::TimingPoint { bpm: t.beat_length, offset: t.time, inherited: false }).collect(),
        beatmap_id: d.ids[0], set_id: d.ids[1], thread_id: d.ids[2], grades: d.grades, local_offset: d.offsets.0 as i16,
        stack_leniency: general("StackLeniency").and_then(|v| v.parse::<f32>().ok()).map_or(0.7, |v| v.clamp(0.0, 1.0)), mode: d.mode.clamp(0, 3) as u8,
        source: d.source.clone(), tags: bm.metadata.get("Tags").cloned().unwrap_or_default(), online_offset: d.offsets.1 as i16, title_font: d.title_font.clone(),
        unplayed: !d.played, last_played: d.last_played, folder: d.path.parent()?.file_name()?.to_string_lossy().into_owned(), mania_scroll_speed: d.mania_speed,
        ignore_sound: d.db_visual[0], ignore_skin: d.db_visual[1], disable_storyboard: d.db_visual[2], disable_video: d.db_visual[3], visual_override: d.db_visual[4],
        ..Default::default()
    })
}

/// An http(s) URL opens in the default browser
fn open_url(url: &str) {
    #[cfg(target_os = "wasi")]
    return osm_render::web::open_url(url);
    #[allow(unreachable_code)]
    // shortcut: Android through the activity manager's command line, not an Intent from the activity over JNI
    let (cmd, args): (&str, &[&str]) = if cfg!(windows) { ("cmd", &["/C", "start", ""]) } else if cfg!(target_os = "macos") { ("open", &[]) }
        else if cfg!(target_os = "android") { ("/system/bin/am", &["start", "-a", "android.intent.action.VIEW", "-d"]) } else { ("xdg-open", &[]) };
    let mut c = osm_assets::command(cmd);
    c.args(args).arg(url);
    std::thread::spawn(move || { let _ = c.status(); });
}

fn display_name(d: &osm_render::select::Diff) -> String {
    if !d.artist.is_empty() { format!("{} - {}", d.artist, d.title) }
    else if !d.title.is_empty() { d.title.clone() }
    else { d.path.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned()) }
}

/// Beatmap options. shortcut: always the full list (stable drops the last three when its flag is off,
/// not traced; true in plain song select).
fn beatmap_options(ctx: &Ctx, d: &osm_render::select::Diff) -> osm_render::dialog::Dialog {
    use osm_render::dialog::*;
    let o = ctx.opts.borrow();
    let lilac = [208, 125, 216];
    Dialog::new(o.l("SongSelection_ThisBeatmap").replace("{0}", &display_name(d)))
        .opt(o.l("SongSelection_Collection"), YELLOW_GREEN, Some("collections"))
        .opt(o.l("SongSelection_Delete"), ORANGE_RED, Some("delete"))
        .opt(o.l("SongSelection_RemoveFromUnplayed"), lilac, Some("unplayed"))
        .opt(o.l("SongSelection_ClearLocalScores"), lilac, Some("clear-scores"))
        .opt(o.l("SongSelection_Edit"), ORANGE_RED, Some("edit"))
        .opt(o.l("General_Cancel"), GRAY, None)
}

/// stable's `DisplayTitle`: the set name plus " [Version]" (the .osu file name alone without artist and title).
fn display_title(d: &osm_render::select::Diff) -> String {
    if d.artist.is_empty() && d.title.is_empty() || d.version.is_empty() { display_name(d) } else { format!("{} [{}]", display_name(d), d.version) }
}

/// The delete prompt (beatmap options' Delete..., Shift+Delete): a folder with several maps (not osz2) offers all difficulties, only
/// this one or every visible map; otherwise the whole beatmap.
fn delete_options(ctx: &Ctx, sel: &osm_render::select::SongSelect) -> Option<osm_render::dialog::Dialog> {
    use osm_render::dialog::*;
    let d = sel.selected()?;
    let o = ctx.opts.borrow();
    let dlg = Dialog::new(o.l("SongSelection_DeleteFromDisk").replace("{0}", &display_title(d)));
    let dlg = if sel.all.iter().flatten().filter(|x| x.path.parent() == d.path.parent()).count() > 1 && !d.osz2 {
        dlg.opt(o.l("SongSelection_DeleteAllDifficulties"), ORANGE_RED, Some("delete-set"))
            .opt(o.l("SongSelection_DeleteOnlyThisDifficulty"), ORANGE_RED, Some("delete-map"))
            .opt(o.l("SongSelection_DeleteAllVisible"), RED, Some("delete-visible"))
    } else { dlg.opt(o.l("SongSelection_DeleteThisBeatmap"), ORANGE_RED, Some("delete-set")) };
    Some(dlg.opt(o.l("SongSelection_NoCancel"), GRAY, None))
}

/// A beatmap options pick (and the prompts it opens). Remove from Unplayed: clears the flag and notifies in SkyBlue for 3000 ms.
/// Deleting stops the music first (`free_music`) and returns true: the selection moved, its preview starts anew.
/// shortcut: the editor is not ported (the "Not implemented" notice).
fn beatmap_option(ctx: &Ctx, sel: &mut osm_render::select::SongSelect, id: &str, h: f32, free_music: &mut dyn FnMut()) -> bool {
    use osm_render::dialog::*;
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    let Some(d) = sel.selected().cloned() else { return false };
    let confirm = |q: String, id: &'static str| { let o = ctx.opts.borrow(); Dialog::new(q).opt(o.l("General_Confirm"), YELLOW_GREEN, Some(id)).opt(o.l("General_Cancel"), ORANGE_RED, None) };
    match id {
        "unplayed" => {
            sel.edit_selected(|d| d.played = true);
            let t = ctx.opts.borrow().l("SongSelection_RemovedFromUnplayedSongs").replace("{0}", &display_name(&d));
            ctx.notes.borrow_mut().show(&t, [135, 206, 235], 3000.0, None, now, h);
        }
        "delete" => if let Some(dlg) = delete_options(ctx, sel) { ctx.dialogs.borrow_mut().show(dlg) },
        "collections" => {
            let set = sel.all.iter().flatten().filter(|x| x.path.parent() == d.path.parent()).map(map_md5).collect();
            let library = sel.all.iter().flatten().map(|x| x.md5.clone()).filter(|m| !m.is_empty()).collect();
            let target = osm_render::collections::Target { md5: map_md5(&d), set, title: d.display_title_full(false), set_title: display_name(&d) };
            ctx.collections.borrow_mut().show(now, sel.collections.clone(), library, target, ctx.opts.borrow().strings());
        }
        "clear-scores" => ctx.dialogs.borrow_mut().show(confirm("Are you sure you want to delete all local scores on this beatmap?".into(), "clear-scores-yes")),
        "clear-scores-yes" => {
            if let Err(e) = clear_scores(ctx.inst, &d) { eprintln!("clearing scores: {e}") }
            let t = ctx.opts.borrow().l("SongSelection_ClearedScores").replace("{0}", &display_name(&d));
            ctx.notes.borrow_mut().show(&t, [50, 205, 50], 3000.0, None, now, h);
        }
        "delete-visible" => {
            let n = sel.visible_maps();
            let o = ctx.opts.borrow();
            let mut notes = ctx.notes.borrow_mut();
            if n == 0 { notes.show_default(&o.l("SongSelection_NoMapsVisible"), now, h) }
            else if n == sel.all.iter().map(Vec::len).sum::<usize>() { notes.show_default(&o.l("SongSelection_CantDeleteAllMaps"), now, h) }
            else {
                let q = o.l("SongSelection_ConfirmDeleteManyBeatmaps").replace("{0}", &n.to_string());
                drop((o, notes));
                ctx.dialogs.borrow_mut().show(confirm(q, "delete-visible-yes"));
            }
        }
        "delete-set" | "delete-map" | "delete-visible-yes" => {
            free_music();
            ctx.watch.mute();
            // stable's "all visible" deletes the current difficulty once per counted map, each time the selection moves on to its
            // neighbour (the count can't change while the prompt is open: dialogs take all input)
            let n = if id == "delete-visible-yes" { sel.visible_maps() } else { 1 };
            for _ in 0..n {
                let Some(d) = sel.selected().cloned() else { break };
                let dir = d.path.parent().unwrap_or(Path::new("")).to_path_buf();
                let mut deleted = ctx.db_deleted.borrow_mut();
                let gone: Vec<PathBuf> = if id == "delete-set" {
                    let t = ctx.opts.borrow().l("SongSelection_DeletedFromDisk").replace("{0}", &display_title(&d));
                    ctx.notes.borrow_mut().show(&t, RED, 3000.0, None, now, h);
                    let maps: Vec<PathBuf> = sel.all.iter().flatten().filter(|x| x.path.parent() == Some(&dir)).map(|x| x.path.clone()).collect();
                    // a map right in the Songs folder: only its audio file goes
                    if dir == ctx.inst.join("Songs") {
                        let audio = std::fs::read(&d.path).ok().and_then(|b| osm_beatmap::parse(&osm_beatmap::decode(&b)).general.get("AudioFilename").map(|a| dir.join(a.trim())));
                        if let Some(a) = audio { let _ = osm_assets::trash::send(&a); }
                        deleted.extend(maps.iter().cloned());
                    } else if osm_assets::trash::send(&dir).inspect_err(|e| eprintln!("deleting {}: {e}", dir.display())).is_ok() { deleted.push(dir) }
                    maps
                } else {
                    if osm_assets::trash::send(&d.path).inspect_err(|e| eprintln!("deleting {}: {e}", d.path.display())).is_ok() { deleted.push(d.path.clone()) }
                    vec![d.path.clone()]
                };
                drop(deleted);
                sel.remove_maps(now, &gone);
            }
            ctx.watch.unmute();
            ctx.save_db(&sel.all);
            ctx.library_gen.set(ctx.library_gen.get() + 1);
            return true;
        }
        _ => ctx.not_implemented(h),
    }
    false
}

/// collection.db: stable marks it dirty and saves it later; written at once here (via a temp file) so it can't be lost.
/// Where a map update downloads to: the .osu file's name + "_" (stable's).
fn update_tmp(path: &Path) -> PathBuf { let mut p = path.as_os_str().to_owned(); p.push("_"); PathBuf::from(p) }

/// Starts updating the selected map (stable's UpdateDifficulty): its icon fades, the watcher ignores its folder, and the server's
/// current .osu (`/web/maps/<file name>`) downloads beside it; the result comes back on `tx`.
/// shortcut: osz2 packages can't be updated (the library has none yet: stable reads them packed, the port doesn't load them)
fn start_map_update(ctx: &Ctx, sel: &mut osm_render::select::SongSelect, tx: &std::sync::mpsc::Sender<(PathBuf, bool)>, now: f64) {
    let Some(path) = sel.selected().map(|d| d.path.clone()) else { return };
    sel.update_started(now);
    if let Some(dir) = path.parent() { ctx.watch_mute.borrow_mut().push((dir.to_path_buf(), f64::INFINITY)) }
    let name = path.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned());
    let url = format!("{}/web/maps/{}", osm_render::bancho::web("osu"), osm_render::leaderboard::url_encode(&name));
    let tx = tx.clone();
    std::thread::spawn(move || {
        let tmp = update_tmp(&path);
        let ok = http_get(&url).is_some_and(|b| std::fs::write(&tmp, b).is_ok());
        if !ok { let _ = std::fs::remove_file(&tmp); }
        let _ = tx.send((path, ok));
    });
}

fn save_collections(ctx: &Ctx, version: i32, cs: &[(String, Vec<String>)], h: f32) {
    let tmp = ctx.inst.join("collection.db.tmp");
    if std::fs::write(&tmp, osm_db::write_collections(version, cs)).and_then(|_| std::fs::rename(&tmp, ctx.inst.join("collection.db"))).is_err() {
        ctx.notes.borrow_mut().show_default("Couldn't save collection.db.", ctx.t0.elapsed().as_secs_f64() * 1000.0, h)
    }
}

/// A map's MD5 (osu!.db's, else the file's).
fn map_md5(d: &osm_render::select::Diff) -> String {
    if !d.md5.is_empty() { return d.md5.clone() }
    std::fs::read(&d.path).map(|b| osm_assets::osz2::md5(&b).iter().map(|x| format!("{x:02x}")).collect()).unwrap_or_default()
}

/// "Clear local scores": the map's entry leaves scores.db (by the .osu's MD5).
fn clear_scores(inst: &Path, d: &osm_render::select::Diff) -> std::io::Result<()> {
    let path = inst.join("scores.db");
    let Ok(b) = std::fs::read(&path) else { return Ok(()) };
    let md5 = map_md5(d);
    let Some(out) = osm_db::remove_scores(&b, &md5)? else { return Ok(()) };
    let tmp = inst.join("scores.db.tmp");
    std::fs::write(&tmp, out).and_then(|_| std::fs::rename(&tmp, &path))
}

/// stable's fail animation clock: each 60 Hz tick while the BASS frequency is above 101 it is applied to the music
/// and lowered by 300 (pitch and speed drop together); then the fail menu opens. It starts from the file's own frequency (`initial`),
/// so 48 kHz files fail ~9 % slower than 44.1 kHz ones. `rate` = music speed since the tick at wall ms `last`, when the song time was `song`.
/// The tempo (DT / HT) stays while the frequency drops; NC's raised frequency is replaced by the file's at the first tick.
struct Fail { freq: f64, initial: f64, tempo: f64, rate: f64, ticks: u32, last: f64, song: f64, /// wall ms of the fail
    t0: f64 }

impl Fail {
    const TICK: f64 = 1000.0 / 60.0;
    /// The replay speed changed the tempo mid-fail: the song time goes on at the new rate from `now` (the ticks keep their times);
    /// returns the song time then.
    fn retempo(&mut self, now: f64, tempo: f64) -> f64 {
        let song = self.song_at(now);
        self.rate *= tempo / self.tempo;
        self.tempo = tempo;
        self.song = song - (now - self.last).max(0.0) * self.rate;
        song
    }
    /// The music's frequency now, relative to the file's (the last tick's).
    fn freq_ratio(&self) -> f64 { if self.ticks == 0 { 1.0 } else { (self.freq + 300.0) / self.initial } }
    fn song_at(&self, now: f64) -> f64 { self.song + (now - self.last).max(0.0) * self.rate }
    /// Animation ticks at `now`, fractional (drawn smoothly; stable's whole ticks with `extras` off), stopping where the ticks stopped.
    fn anim(&self, now: f64) -> f32 {
        let k = ((now - self.t0) / Self::TICK).clamp(0.0, self.ticks as f64);
        (if osm_render::extras::enabled() { k } else { k.floor() }) as f32
    }
    /// Runs the ticks due by `now`; true once the menu should open.
    fn advance(&mut self, now: f64, mut set_rate: impl FnMut(f64)) -> bool {
        while now >= self.last + Self::TICK || self.ticks == 0 {
            let at = if self.ticks == 0 { now } else { self.last + Self::TICK };
            if self.freq <= 101.0 { return true }
            (self.song, self.last) = (self.song_at(at), at);
            set_rate(self.freq / self.initial);
            self.rate = self.tempo * self.freq / self.initial;
            self.freq -= 300.0;
            self.ticks += 1;
        }
        false
    }
}

/// The epilepsy warning (`EpilepsyWarning: 1`, not on a retry): the built-in `epilepsy` sprite at the screen centre in the Player's
/// metadata layer, fading in over 200 ms as the Player starts and out over [3000, 3400]; an intro skip fades it out over 200 ms from
/// where it is.
struct Epilepsy { img: Arc<osm_assets::Image>, scale: u32, start: f64, out: Option<(f64, f32)> }

impl Epilepsy {
    fn alpha(&self, now: f64) -> f32 {
        let a = ((now - self.start) / 200.0).clamp(0.0, 1.0).min(1.0 - ((now - self.start - 3000.0) / 400.0).clamp(0.0, 1.0)) as f32;
        self.out.map_or(a, |(t, a0)| a0 * (1.0 - ((now - t) / 200.0).clamp(0.0, 1.0) as f32))
    }
    fn skip(&mut self, now: f64) { if self.out.is_none() { self.out = Some((now, self.alpha(now))) } }
    /// In the metadata layer (right above the song title, under the hit objects), darkened like it; while the map is still loading
    /// stable draws that layer again over everything, so it goes under the cursor then.
    fn draw(&self, cv: &mut osm_render::draw::Canvas, now: f64, loaded: bool) {
        let a = self.alpha(now);
        if a <= 0.0 { return }
        let k = cv.h as f32 / 480.0 * 0.625 / self.scale as f32;
        let at = if loaded { cv.under } else { cv.cursor.unwrap_or(cv.cmds.len()) }.min(cv.cmds.len());
        cv.cmds.insert(at, osm_render::draw::Cmd::Sprite { img: self.img.clone(), cx: cv.w as f32 / 2.0, cy: cv.h as f32 / 2.0, w: self.img.w as f32 * k, h: self.img.h as f32 * k,
            ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0 - cv.metadata_dark; 3], alpha: a, additive: false });
        for c in [cv.cursor.as_mut(), cv.hud.as_mut(), Some(&mut cv.overlay)].into_iter().flatten().filter(|c| **c >= at) { *c += 1 }
    }
}

/// stable's bloom renderer alpha: a static (0.2 at start-up) every bloom effect sets, so a fail fades its blur in from what the last
/// effect left (`game`'s render thread).
static BLOOM_ALPHA: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3E4CCCCD);

/// The map's storyboard file "Artist - Title (Creator).osb", named from the .osu's headers (`src`), in its `folder`.
fn read_osb(src: &str, folder: &Path) -> Option<Vec<u8>> {
    let head = osm_beatmap::parse(src);
    let m = |k: &str| head.metadata.get(k).map_or("", |s| s.as_str());
    let name = osm_beatmap::storyboard::osb_name(m("Artist"), m("Title"), m("Creator"), {
        // the audio file's name without its folder (either separator) and extension
        let f = head.general.get("AudioFilename").map_or("", |s| s.as_str()).rsplit(['/', '\\']).next().unwrap_or("");
        f.rfind('.').map_or(f, |i| &f[..i])
    });
    osm_render::storyboard::find_ci(folder, &name).and_then(|p| std::fs::read(p).ok())
}

/// The gameplay options a play's scene takes from the cfg (game and video export).
fn scene_options(scene: &mut Scene, cfg: &options::Cfg) {
    scene.snaking = cfg.bool("SnakingSliders", true);
    scene.hidden_first_approach = cfg.bool("HiddenShowFirstApproach", true);
    scene.progress_bar = match cfg.str("ProgressBarType") { Some("Off" | "0") => 0, Some("TopRight" | "2") => 2, Some("BottomRight" | "3") => 3, Some("Bottom" | "4") => 4, _ => 1 };
    scene.combo_burst = cfg.bool("ComboBurst", false);
    scene.score_meter = match cfg.str("ScoreMeter") { Some("None" | "0") => 0, Some("Colour" | "1") => 1, _ => 2 };
    scene.score_meter_scale = cfg.num("ScoreMeterScale", 1.0).clamp(0.5, 5.0) as f32;
    scene.hit_lighting = cfg.bool("HitLighting", true);
    scene.my_pc_sucks = cfg.bool("MyPcSucks", false);
    scene.combo_ball = cfg.bool("ComboColourSliderBall", true);
}

/// The Player's frame under its own overlays (game and video export): the scene at song time `t`, the background / storyboard under it
/// (`wall`: game clock ms) and stable's bloom pass. `fail`: fail animation ticks; `bloom`: cfg Shaders (not paused); `fade`: a screen
/// fade's bloom (alpha, transition idle); `dim`: the dim level; `music_hz`: the music file's rate; `fail_alpha_from`: the shared alpha when
/// failing started.
#[allow(clippy::too_many_arguments)]
fn play_frame(scene: &Scene, bg: &mut osm_render::playbg::PlayBg, sprites: &osm_render::skinned::Sprites, t: i32, wall: f64, (w, h): (usize, usize), fail: f32, bloom: bool,
    fade: Option<(f32, bool)>, mods: i32, dim: f64, music_hz: f32, fail_alpha_from: &mut Option<f32>) -> osm_render::draw::Canvas {
    let mut cv = scene.draw_skinned_failing(t, w, h, sprites, fail);
    bg.tint = scene.catch().map_or(1.0, |c| c.bg_tint(scene.clock.as_ref().map_or(0.0, |c| c.1)));
    let bursts: Vec<i32> = scene.combo_bursts().iter().map(|b| b.0).collect();
    bg.draw(&mut cv, t, wall, &bursts, scene.spinner_cover(t, sprites, fail));
    // Player flash (below the low-HP and spinner cases): 1 at a combo burst (dim level < 100) or a kiai start (the fountain, any
    // dim), −0.05 per 60 Hz frame; additive bloom at 0.2 of it
    let burst = bursts.iter().copied().filter(|&b| b <= t && dim < 100.0).max();
    let flash = burst.into_iter().chain(scene.kiai_starts().filter(|&k| k <= t)).max().map_or(0.0, |s| (1.0 - (t - s) as f32 * 0.003).max(0.0));
    // stable's bloom pass (UpdateBloomEffects), one alpha shared by all its uses and kept across plays (`BLOOM_ALPHA`):
    // - real HP < 40 (not NoFail / Relax / Autopilot): the frame again through the bloom shader, red + (40 − shown HP) / 160, alpha 1;
    //   while failing the blur widens with the dropping frequency (0.006 · (initial − freq) / initial, initial = the file's rate) and
    //   the alpha climbs 0.01 per 60 Hz frame from wherever the last effect left it
    // - else a spinner as the current object, unless a screen fade set the pass this frame: additive, 0.008,
    //   alpha min(0.5, (rotations − required + 1) / (0.6 · required))
    // - else the combo-burst flash: additive, alpha 0.2 of it
    // - else no pass, which also cancels a screen fade's
    // `fade` (alpha, transition idle): the screen fade's pass, set earlier in the same update (it writes the shared alpha); the
    // low-HP case needs the transition idle. Failing under a fade: stable's 60 Hz ticks re-set the fail pass, every other update
    // keeps the fade's (0.004, its alpha) with the last red tint; drawn as the latter, the climb continuing from the fade's alpha.
    let mut a = fade.map_or(f32::from_bits(BLOOM_ALPHA.load(Relaxed)), |f| f.0);
    if bloom && scene.hp_at(t) < 40.0 && mods & (1 | 128 | 8192) == 0 && fade.is_none_or(|f| f.1) {
        let red = ((40.0 - scene.judged().hp_display_at(t)) / 160.0).max(0.0) as f32;
        let mag = if fail > 0.0 && fade.is_some() {
            *fail_alpha_from = Some(a - 0.01 * fail.floor());
            0.004
        } else if fail > 0.0 {
            let from = *fail_alpha_from.get_or_insert(a);
            a = (from + 0.01 * fail.floor()).min(1.0);
            0.006 * 300.0 * fail.floor() / music_hz
        } else { a = 1.0; 0.0001 };
        cv.cmds.push(osm_render::draw::Cmd::Bloom { mag, alpha: a, redtint: red, additive: false });
    } else if let Some((rot, req)) = scene.spinning_at(t).filter(|_| bloom && fade.is_none()) {
        a = ((rot.abs() - req + 1) as f32 / (req as f32 * 0.6)).clamp(0.0, 0.5);
        cv.cmds.push(osm_render::draw::Cmd::Bloom { mag: 0.008, alpha: a, redtint: 0.0, additive: true });
    } else if bloom && flash > 0.0 {
        a = flash * 0.2;
        cv.cmds.push(osm_render::draw::Cmd::Bloom { mag: 0.0001, alpha: a, redtint: 0.0, additive: true });
    }
    BLOOM_ALPHA.store(a.to_bits(), Relaxed);
    cv
}

/// stable's play seed (mania's Random mod): the game clock at a play's start, kept for Auto and replays.
static PLAY_SEED: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The play mode song select left (cfg `LastPlayMode`: enum name, or its number).
/// A taiko replay frame's position (stable's taiko ruleset cursor): x 0 with a first button (Left1 / Right1) held, 640 with only a second
/// one, else 320; y 9999.
fn taiko_frame_pos(keys: i32) -> (f32, f32) { (if keys & 3 != 0 { 0.0 } else if keys & 12 != 0 { 640.0 } else { 320.0 }, 9999.0) }

fn last_play_mode(ctx: &Ctx) -> i32 {
    let o = ctx.opts.borrow();
    let lpm = o.cfg.str("LastPlayMode").unwrap_or("Osu");
    osm_render::select::MODE_CFG.iter().position(|m| m.eq_ignore_ascii_case(lpm.trim())).map(|i| i as i32).or_else(|| lpm.trim().parse().ok().filter(|m| (0..4).contains(m))).unwrap_or(0)
}

/// cfg ManiaSpeed (1..40, a stored 1 reads as 12).
fn mania_speed(ctx: &Ctx) -> i32 { let v = ctx.opts.borrow().cfg.num("ManiaSpeed", 12.0).clamp(1.0, 40.0) as i32; if v == 1 { 12 } else { v } }

/// Drops a server-refused map's ranked status (stable's beatmap submission error); returns how many diffs changed.
fn unsubmit(sets: &mut [Vec<osm_render::select::Diff>], md5: &str) -> usize {
    sets.iter_mut().flatten().filter(|d| d.md5 == md5 && d.status > 2).map(|d| d.status = 0).count()
}

/// A map's mania scroll speed: osu!.db's per-map one with UsePerBeatmapManiaSpeed (once saved), else cfg ManiaSpeed.
/// `sets`: the library (song select holds `ctx.sets` borrowed and passes its own)
fn map_mania_speed(ctx: &Ctx, sets: &[Vec<osm_render::select::Diff>], map_path: &Path) -> i32 {
    let per_map = ctx.opts.borrow().cfg.bool("UsePerBeatmapManiaSpeed", false);
    let map_speed = sets.iter().flatten().find(|d| d.path == map_path).map_or(0, |d| d.mania_speed as i32);
    if per_map && map_speed > 0 { map_speed.clamp(1, 40) } else { mania_speed(ctx) }
}

/// "12 (fixed)" / "12 (BPM scale)": the speed and how it scales.
fn mania_speed_text(ctx: &Ctx, speed: i32) -> String {
    let o = ctx.opts.borrow();
    format!("{speed} ({})", o.l(if o.cfg.bool("ManiaSpeedBPMScale", false) { "ConfigMania_BPMscale" } else { "ConfigMania_Fixed" }))
}

/// .NET's `List.BinarySearch` (the list need not be sorted; that changes what it finds, like stable).
fn net_binary_search(v: &[i32], x: i32) -> Option<usize> {
    let (mut lo, mut hi) = (0i32, v.len() as i32 - 1);
    while lo <= hi {
        let mid = lo + ((hi - lo) >> 1);
        match v[mid as usize].cmp(&x) { std::cmp::Ordering::Equal => return Some(mid as usize), std::cmp::Ordering::Less => lo = mid + 1, _ => hi = mid - 1 }
    }
    None
}

/// Plays `map_path` (`replay`: watches these recorded inputs instead); true = play it again (pause / fail menu or ranking Retry).
/// Where gameplay's draw lists are recorded (Options > Graphics > Threading mode).
enum Renderer { Thread(std::thread::JoinHandle<()>), Inline(Box<dyn FnMut() -> bool>) }

impl Renderer {
    /// a snapshot was just posted: wake the draw thread (single-threaded: nothing yet, `flush` records it once the slot is unlocked)
    fn kick(&mut self) { if let Renderer::Thread(t) = self { t.thread().unpark() } }
    /// single-threaded: record the posted snapshot's draw list now (the slot's lock must be released)
    fn flush(&mut self) { if let Renderer::Inline(step) = self { step(); } }
}

fn game(win: &mut Window, ctx: &Ctx, map_path: &Path, replay: Option<Vec<Input>>) -> bool {
    // stable builds the mania stage (and starts its key labels' fade) as its background load begins, before the map is read
    let entered = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    close_options(ctx);
    // stable's replay start time (a skin preview: Auto from the preview point), reset once the Player loaded
    let start_at = ctx.replay_start.take().max(0);
    // the skin preview keeps the options open (expanded) over the play
    if start_at > 0 { ctx.opts.borrow_mut().open(ctx.t0.elapsed().as_secs_f64() * 1000.0) }
    let (mut w, mut h) = win.get_size();
    // watching a replay drops Cinema (and Auto with it) from the selected mods
    if replay.is_some() && ctx.mods.get() & osm_render::modselect::CINEMA != 0 { ctx.mods.set(ctx.mods.get() & !(osm_render::modselect::AUTO | osm_render::modselect::CINEMA)) }
    let mods = ctx.mods.get();
    // osmium's hit object brightness past 100 %: the screen raised (eased) while playing with focus, eased back as the Player goes (any return)
    let lift_to = object_target(&ctx.opts.borrow().cfg);
    ctx.object_k.set(lift_to);
    struct Unlift<'a>(&'a std::cell::Cell<f32>);
    impl Drop for Unlift<'_> { fn drop(&mut self) { osm_render::brightness::set_lift(1.0); self.0.set(1.0) } }
    let _unlift = Unlift(&ctx.object_k);
    // the player's own speeds for DT / NC / HT (osmium's custom speed); a watched replay plays at stable's
    // (the replay of the play just finished keeps the rates it was played at)
    if !(replay.is_some() && ctx.keep_rates.take()) {
        let (dt, ht) = if replay.is_some() { osm_beatmap::score::STABLE_RATES } else { user_rates(&ctx.opts.borrow().cfg) };
        osm_beatmap::score::set_rates(dt, ht);
    }
    let cinema = mods & osm_render::modselect::CINEMA != 0;
    let src = osm_beatmap::decode(&std::fs::read(map_path).expect("read map"));
    let folder = map_path.parent().unwrap().to_path_buf();
    // storyboard: the .osu's [Events] then "Artist - Title (Creator).osb", named from the map's headers
    let osb = read_osb(&src, &folder);
    // the .osb's MD5 goes with a score submission
    let osb_md5 = osb.as_deref().map_or(String::new(), osm_render::bancho::md5_hex);
    let osb = osb.map(|b| osm_beatmap::decode(&b));
    // Hard Rock mirrors the playfield while the map is read, like stable; the loader reads the .osb's events too
    let mut bm = osm_beatmap::parse_with(&src, &osm_beatmap::Load { hard_rock: mods & osm_render::modselect::HR != 0, storyboard: osb.as_deref() });
    // the play's mode: a map's own mode, an osu! map plays in the one song select left (converted for mania)
    let map_mode = bm.general.get("Mode").and_then(|m| m.trim().parse::<i32>().ok()).unwrap_or(0);
    let mania = if map_mode == 0 { last_play_mode(ctx) == 3 } else { map_mode == 3 };
    let catch = if map_mode == 0 { last_play_mode(ctx) == 2 } else { map_mode == 2 };
    let taiko = if map_mode == 0 { last_play_mode(ctx) == 1 } else { map_mode == 1 };
    // the mode the play counts in (scores, leaderboards, the status line)
    let mode_n = if mania { 3 } else if catch { 2 } else if taiko { 1 } else { map_mode.clamp(0, 3) };
    // osu! / catch plays of maps with 7000+ objects (the header count) always play with ScoreV2 (added to the selected mods, where it stays)
    if !mania && !taiko && bm.object_count >= 7000 { ctx.mods.set(ctx.mods.get() | osm_render::modselect::SCORE_V2) }
    let mods = ctx.mods.get();
    // AutomaticCursorSizing (osu! plays): 1 − 0.7 · (CS after Easy / Hard Rock − 4) / 5
    let cs = osm_beatmap::difficulty::adjust(bm.difficulty.get("CircleSize").copied().unwrap_or(5.0), 1.3, mods);
    ctx.cursor_auto.set(if ctx.opts.borrow().cfg.bool("AutomaticCursorSizing", false) && !mania && !catch && !taiko { 1.0 - 0.7 * (cs - 4.0) as f32 / 5.0 } else { 1.0 });
    // mania: the skin's stage for the key count, the scroll speed (relative to the map's main BPM unless ManiaSpeedBPMScale), the seed
    // (the game clock, except for Auto and replays, which keep the last one)
    let stage_cfg = mania.then(|| osm_render::mania::StageConfig::new(&ctx.sprites().ini, osm_beatmap::mania::keys(&bm, mods)));
    let bpm_scale = ctx.opts.borrow().cfg.bool("ManiaSpeedBPMScale", false);
    // UsePerBeatmapManiaSpeed: the speed osu!.db keeps for this map, when one was saved
    let per_map = ctx.opts.borrow().cfg.bool("UsePerBeatmapManiaSpeed", false);
    let mut speed = map_mania_speed(ctx, &ctx.sets.borrow(), map_path);
    // a watched leaderboard mania replay carries its scroll speeds (the score's version picks how they read); the player's own speed
    // change takes over from them
    let replay_speed = ctx.watch_version.take().filter(|_| replay.is_some() && mania);
    let mut speed_owned = false;
    if mania {
        // the first mania play shows how to change the speed (cfg GuideTips, tip 0)
        let tips = ctx.opts.borrow().cfg.str("GuideTips").unwrap_or("").to_string();
        if !tips.starts_with('1') {
            let (now, h) = (ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
            let msg = { let o = ctx.opts.borrow(); o.l("Tips_ManiaSpeedChange").replace("{0}", &osm_render::bindings::display(o.binds.key(MANIA_FASTER))).replace("{1}", &osm_render::bindings::display(o.binds.key(MANIA_SLOWER))) };
            ctx.notice.borrow_mut().show(&msg, 2500.0, now, h);
            ctx.opts.borrow_mut().cfg.set("GuideTips", format!("1{}", tips.get(1..).unwrap_or("")));
        }
    }
    if replay.is_none() && mods & osm_render::modselect::AUTO == 0 && std::env::var_os("OSM_PLAY_AUTO").is_none() { PLAY_SEED.store(ctx.t0.elapsed().as_millis() as i32, Relaxed) }
    let relative_speed = Arc::new(osm_audio::AtomicU64::new(osm_beatmap::mania::relative_speed(&bm, mods, speed, bpm_scale).to_bits()));
    let mania_opts = stage_cfg.as_ref().map(|c| osm_beatmap::judge::ManiaOpts { relative_speed: f64::from_bits(relative_speed.load(Relaxed)), hit_position: c.hit_position,
        split: c.split(mods), special: c.special, seed: PLAY_SEED.load(Relaxed) });
    // the map's own visual settings (stable keeps them in osu!.db) once they were changed for it, else the options'
    let vs = match ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).map(|d| d.db_visual) {
        Some([s, k, b, v, true]) => osm_render::visual::Settings::from_map(&ctx.opts.borrow().cfg, [s, k, b, v], ctx.dim_level.borrow().get(&folder).copied()),
        _ => osm_render::visual::Settings::from_cfg(&ctx.opts.borrow().cfg),
    };
    // Cinema: dim 0, storyboard + video on, beatmap skin and hitsounds not ignored, for this play only
    let vs = if cinema { osm_render::visual::Settings { dim: 0.0, storyboard_off: false, video_off: false, skin_off: false, hitsounds_off: false } } else { vs };
    // stable's Player leaves at once ("can't load beatmap") when the loader threw, when a colour it reads (beatmap skin on) is
    // unreadable, when a background/video that loads has an unreadable offset, or with no objects / no timing points
    let file_loads = |f: &str| osm_render::storyboard::find_ci(&folder, f).is_some();
    let bad_offset = bm.event_images.iter().any(|e| e.offset.is_none() && file_loads(&e.file));
    if bm.load_error.is_some() || (bm.colour_error && !vs.skin_off) || bad_offset || bm.hit_objects.is_empty() || bm.timing_points.is_empty() {
        if let Some(e) = &bm.load_error { eprintln!("map not loaded: {e}") }
        let (now, h) = (ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        ctx.notes.borrow_mut().show_default(&ctx.opts.borrow().l("Player_CantLoadBeatmap"), now, h);
        return false;
    }
    win.set_title(&format!("osu! - {} - {}", bm.metadata.get("Title").map_or("", |s| s.as_str()), bm.metadata.get("Version").map_or("", |s| s.as_str())));
    // Target Practice (osu! plays): the objects become its circles, from the play's seed
    // (the map as read is kept: once the audio length is known its spinners are clamped and the circles made again from it)
    let mut target_src = (mode_n == 0 && mods & osm_render::modselect::TARGET != 0).then(|| (bm.clone(), PLAY_SEED.load(Relaxed), h as u32));
    if let Some((src, seed, height)) = &target_src { bm = osm_beatmap::target::generate(src, mods, *seed, *height) }
    let mut bank = osm_audio::Bank::new(map_path.parent().filter(|_| !vs.hitsounds_off), ctx.sample_dir.borrow().as_deref(), ctx.builtin);
    bank.preload_map(&bm);

    // catch: the play's combo colours (the beatmap's with beatmap skins on, else the skin's), which the banana conversion counts
    let catch_colours: Vec<(u8, u8, u8)> = if !vs.skin_off && bm.has_colours { (1..=8).filter_map(|i| bm.colours.get(&format!("Combo{i}")).copied()).collect() }
        else { Some(ctx.sprites().ini.combo_colours()).filter(|c| !c.is_empty()).unwrap_or_else(|| vec![(255, 192, 0), (0, 202, 0), (18, 124, 255), (242, 24, 57)]) };
    let catch_opts = catch.then(|| osm_beatmap::judge::CatchOpts { combo_colours: catch_colours.len() });
    let mut session = Session::new(&bm, mods, Opts { window_height: h as u32, replay_to_end: ctx.replay_to_end.get(), mania: mania_opts, catch: catch_opts, taiko, start: start_at, ..Opts::default() });
    // stable's mania converter throws on some maps (a slider without repeats), its catch converter on sliders over a minute: the map can't load
    if let Some(e) = session.mania_load_error().or(session.catch_load_error()) {
        eprintln!("map not loaded: {e}");
        let (now, h) = (ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        ctx.notes.borrow_mut().show_default(&ctx.opts.borrow().l("Player_CantLoadBeatmap"), now, h);
        return false;
    }
    let first = bm.hit_objects.first().map_or(0, |o| o.time);
    let first_note = session.mania_notes().first().map_or(first, |n| n.start);
    let sb = osm_beatmap::storyboard::parse(&src, osb.as_deref());
    // the play starts at −lead-in; a long intro gets a skip button instead of being cut
    let preempt = first - session.t_start - 1;
    let song_start = osm_render::skip::song_start_in(&bm, preempt, sb.earliest, mania);
    // a start time past the lead-in: the song starts 5 ms after it, no intro to skip
    let (lead_in, song_start) = (-song_start, if start_at > 0 && start_at + 5 >= -song_start { start_at + 5 } else { song_start });
    let framerate = ctx.sprites().ini.get("General", "AnimationFramerate").and_then(|v| v.trim().parse().ok());
    let mut skip = osm_render::skip::target(&bm, song_start, preempt).filter(|_| song_start <= 0).map(|tg| osm_render::skip::Skip::new(tg, ctx.t0.elapsed().as_secs_f64() * 1000.0));
    // its animation (hundreds of frames in some skins) decodes on a thread like the rest of the load, not in front of the outro
    let mut skip_load = skip.is_some().then(|| {
        let (skin_dir, builtin, hires) = (ctx.skin_dir.borrow().clone(), ctx.builtin, ctx.hires_applied.get());
        std::thread::spawn(move || osm_render::skip::load_frames(&SkinLookup { beatmap_dir: None, skin_dir, builtin, hires }))
    });
    // the replay's skip frame (stable's SkipBoundary: the skip point, 0 without one)
    let skip_boundary = skip.as_ref().map_or(0, |s| s.target);
    // outro skip: offered, used
    let mut outro_skip = (false, false);
    let song_start = song_start as f64;
    // the Player loads in the background while song select's outro plays: music, storyboard samples and textures on threads,
    // the song waits for all three. Opening them here froze the first frame 70-370 ms and ate the outro.
    let mut music_load = Some({ let p = bm.general.get("AudioFilename").map(|f| folder.join(f)); std::thread::spawn(move || p.and_then(|p| osm_audio::Music::open(&p))) });
    let mut music = None;
    let mut scene = Scene::from_judged(&bm, mods, session.snapshot(&bm, true));
    // input frames the render thread's scene has: each snapshot posted to it carries only the ones after
    let mut frames_sent = session.input_count();
    scene_options(&mut scene, &ctx.opts.borrow().cfg);
    scene.beatmap_skin = !vs.skin_off;
    scene.lead_in = lead_in;
    scene.key_overlay = (ctx.opts.borrow().cfg.bool("KeyOverlay", false) || replay.is_some() || mods & 0x800 != 0) && !cinema; // Cinema disposes it
    scene.key_overlay_on_top = replay.is_some() || mods & 0x800 != 0;
    // Cinema hides the game cursor for the whole play (paused too): it fades out from here
    if cinema { scene.cursor_out = Some(ctx.t0.elapsed().as_secs_f64() * 1000.0) }
    // replay mode (a replay or Auto) keeps the mod icons on screen
    scene.mod_icons_stay = replay.is_some() || std::env::var_os("OSM_PLAY_AUTO").is_some() || mods & osm_render::modselect::AUTO != 0;
    // lazer skin layouts: what their text items show (the star rating / max pp only when one shows them: that calculation takes a moment)
    if let Some(l) = ctx.sprites().layout.as_ref() {
        // (the player as the replay overlay names them below: a watched score's player, Auto's "osu!", else the cfg name)
        let player = ctx.watch_player.borrow().clone().filter(|_| replay.is_some())
            .unwrap_or_else(|| if mods & osm_render::modselect::AUTO != 0 { "osu!".to_string() } else { ctx.opts.borrow().cfg.str("Username").unwrap_or("").to_string() });
        let stars_pp = if l.wants_difficulty() { std::fs::read(map_path).ok().and_then(|b| osm_beatmap::pp::best(&b, mode_n, mods)) } else { None };
        let status = ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).map_or(0, |d| d.status);
        // your own avatar when you play (shortcut: a watched score's player gets none, upgrade once the watch carries their user id)
        let (avatar, flag) = (replay.is_none() && mods & osm_render::modselect::AUTO == 0).then(|| osm_render::bancho::ME.read().ok()?.as_ref().map(|m| (m.avatar.clone(), m.flag.clone()))).flatten().unwrap_or_default();
        scene.set_hud_info(&bm, show_unicode(&ctx.opts.borrow().cfg), status, stars_pp, player, avatar, flag);
        // the pp counter's calculation, when the layout has one
        if l.places(["osu", "taiko", "fruits", "mania"][mode_n.clamp(0, 3) as usize], osm_render::hud_layout::Kind::Pp).iter().any(|p| *p != osm_render::hud_layout::Place::Native) {
            scene.set_live_pp(std::fs::read(map_path).ok().map(|b| osm_beatmap::pp::LiveFeed::spawn(b, mode_n, mods)));
        }
    }
    // mania: the stage (its sprites: a mania map's folder counts unless beatmap skins are off), the columns' keys
    let column_keys: Vec<Vec<&'static str>> = if let Some(c) = &stage_cfg {
        let split = c.split(mods);
        let lay = osm_render::mania::layout(c, split, w as f32 / (h as f32 / 480.0));
        let skin = SkinLookup { beatmap_dir: (!vs.skin_off).then(|| folder.clone()), ..ctx.skin() };
        let sprites = osm_render::mania::ManiaSprites::load(&skin, c, &lay, osm_beatmap::mania::is_native(&bm));
        let mut m = osm_render::mania::ManiaScene::new(&bm, session.mania_notes(), c.clone(), sprites, split, f64::from_bits(relative_speed.load(Relaxed)));
        let keys = osm_render::mania::column_keys(&ctx.opts.borrow().cfg, c, &lay, split);
        m.key_names = keys.iter().map(|k| k.iter().map(|n| osm_render::bindings::display(n)).collect::<Vec<_>>().join("\n")).collect();
        m.labels_from = Some(entered);
        m.no_barlines = ctx.opts.borrow().cfg.bool("IgnoreBarline", false);
        (m.combo_burst, m.burst_random) = (ctx.opts.borrow().cfg.bool("ComboBurst", false), ctx.sprites().ini.bool("ComboBurstRandom", false));
        scene.set_mania(Some(m));
        keys
    } else { vec![] };
    let catcher_width = osm_beatmap::catch::catcher_width(&bm, mods, h as u32);
    // catch: the playfield (its sprites: the map's folder counts unless beatmap skins are off)
    if catch {
        let skin = SkinLookup { beatmap_dir: (!vs.skin_off).then(|| folder.clone()), ..ctx.skin() };
        let cs = osm_beatmap::difficulty::cs_scale(bm.difficulty.get("CircleSize").copied().unwrap_or(5.0), mods);
        scene.set_catch(Some(osm_render::catch::CatchScene::new(session.catch_objects(), osm_render::catch::CatchSprites::load(&skin, &ctx.sprites().ini), &catch_colours, cs, mods, catcher_width)));
    }
    // taiko: the playfield (its notes may come from the map's folder unless beatmap skins are off; the bar from the skin)
    if taiko {
        let skin = SkinLookup { beatmap_dir: (!vs.skin_off).then(|| folder.clone()), ..ctx.skin() };
        let windows = osm_beatmap::taiko::judge::Judge::new(&bm, mods, vec![]).windows();
        let mut ts = osm_render::taiko::TaikoScene::new(&bm, session.taiko_objects(), osm_render::taiko::TaikoSprites::load(&skin, &ctx.sprites().ini), mods, windows);
        // (stable leaves out the scrolling banner when the storyboard has 10 sprites or more)
        ts.storyboard = sb.sprites.len() >= 10;
        ts.key_names = [TAIKO_INNER_LEFT, TAIKO_INNER_RIGHT, TAIKO_OUTER_LEFT, TAIKO_OUTER_RIGHT].map(|k| osm_render::bindings::display(ctx.opts.borrow().binds.key(k)));
        scene.set_taiko(Some(ts));
    }

    // render thread: always draws the latest snapshot it was handed
    // (results, song time, fail-animation ticks, bloom renderer on, layer alphas, game clock + wall ms)
    let slot: Arc<Mutex<Option<(osm_beatmap::judge::Judged, i32, f32, bool, (f32, f32, f32), (osm_render::skinned::GameClock, f64), Option<osm_render::flashlight::Flashlight>, Option<f32>, Option<(f32, bool)>)>>> = Arc::default();
    let (tx, rx) = mpsc::channel::<osm_render::draw::Canvas>();
    // current window size, read by the render thread (resizing re-renders at the new size instead of stretching)
    let size = Arc::new((AtomicUsize::new(w), AtomicUsize::new(h)));
    let size_r = size.clone();
    let (slot_r, quit) = (slot.clone(), Arc::new(AtomicBool::new(false)));
    let quit_r = quit.clone();
    let sprites = ctx.sprites();
    // beatmap skin: images in the map folder replace the skin's for the elements stable lets a beatmap replace; loaded on a thread
    // during the Player's load (the song waits for it), then swapped in on both threads
    let map_has_images = std::fs::read_dir(&folder).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("png")));
    let load_map_sprites = || {
        let (skin_dir, builtin, folder, skin_cursor, hires) = (ctx.skin_dir.borrow().clone(), ctx.builtin, folder.clone(), ctx.opts.borrow().cfg.bool("UseSkinCursor", false), ctx.hires_applied.get());
        std::thread::spawn(move || osm_render::skinned::Sprites::load_with(&SkinLookup { beatmap_dir: Some(folder), skin_dir, builtin, hires }, skin_cursor).map(Arc::new))
    };
    let mut map_sprites_load = (!vs.skin_off && map_has_images).then(load_map_sprites);
    // beatmap skin elements in use (Visual Settings can flip it before the start), read by the render thread
    let skin_on = Arc::new(AtomicBool::new(!vs.skin_off));
    let skin_on_r = skin_on.clone();
    // the overlay's M1/M2 lamps stay dark while DisableMouseButtons is on (read live: F10 toggles it), unless watching
    let mouse_lamps = Arc::new(AtomicBool::new(true));
    let mouse_lamps_r = mouse_lamps.clone();
    let interface_on = Arc::new(AtomicBool::new(true));
    let interface_r = interface_on.clone();
    let (sprites_tx, sprites_rx) = mpsc::channel::<Arc<osm_render::skinned::Sprites>>();
    let mut play_sprites = sprites.clone();
    // stable draws every background event; the last one that loads is on top, at its offset from the centre ((1, 1) = none)
    let (bg_path, bg_offset) = bm.event_images.iter().rev().filter(|e| !e.video).find_map(|e| Some((osm_render::storyboard::find_ci(&folder, &e.file)?, e.offset?)))
        .map_or((None, (0, 0)), |(p, o)| (Some(p), if o == (1, 1) { (0, 0) } else { o }));
    let (no_fun, breaks) = (ctx.opts.borrow().cfg.bool("IHateHavingFun", false), bm.breaks.clone());
    // the dim level (f64 bits), changed live by the Visual Settings slider
    let dim = Arc::new(osm_audio::AtomicU64::new(vs.dim.to_bits()));
    let dim_r = dim.clone();
    // the map's title-font string from osu!.db (set by the score server; empty offline, then nothing shows);
    // not in taiko, nor on the "osu! tutorial" map
    let title = (bm.general.get("Mode").is_none_or(|m| m.trim() != "1") && bm.metadata.get("Title").map(String::as_str) != Some("osu! tutorial"))
        .then(|| ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).map(|d| d.title_font.clone()).filter(|f| !f.is_empty())).flatten()
        .map(|font| osm_render::title::SongTitle::new(&font, ctx.builtin, h as f32));
    let t0 = ctx.t0;
    // Visual Settings' Storyboard and Video toggles (both live)
    let sb_on = Arc::new(AtomicBool::new(!vs.storyboard_off));
    let video_on = Arc::new(AtomicBool::new(!vs.video_off && ctx.opts.borrow().cfg.bool("Video", true)));
    let (sb_on_r, video_on_r) = (sb_on.clone(), video_on.clone());
    let board_ready = Arc::new(AtomicBool::new(false));
    let board_ready_r = board_ready.clone();
    let load_done = Arc::new(AtomicBool::new(false));
    let load_done_r = load_done.clone();
    // game-clock ms of the load completion (f64 bits, NaN until then): the mod icons start from it
    let load_time = Arc::new(osm_audio::AtomicU64::new(f64::NAN.to_bits()));
    let load_time_r = load_time.clone();
    // the mod icons dimmed to half by a click (their mod bypassed), for the draw thread
    let mod_half = Arc::new(std::sync::atomic::AtomicI32::new(0));
    let mod_half_r = mod_half.clone();
    let sb_skin = osm_render::storyboard::SkinSprites { skin_dir: ctx.skin_dir.borrow().clone(), builtin: ctx.builtin, game_dir: ctx.inst.to_path_buf(), beatmap_skin_off: vs.skin_off };
    let (sb_r, bm_r, folder_r, skin_dir_r, border) = (sb.clone(), bm.clone(), folder.clone(), Some(sb_skin), ctx.skin().find("masking-border"));
    let scale_mode = match ctx.opts.borrow().cfg.str("ScaleMode") { Some("Letterbox" | "0") => 0, Some("WidescreenAlways" | "2") => 2, _ => 1 };
    // the map once the loader clamped its spinners to the track (sent before the song starts)
    let (reload_tx, reload_rx) = mpsc::channel::<osm_beatmap::Beatmap>();
    // the music file's own sample rate (the fail animation's initial frequency), known once the music loaded
    let music_hz = Arc::new(std::sync::atomic::AtomicU32::new(44100f32.to_bits()));
    let music_hz_r = music_hz.clone();
    // the objects' spans and colours for the cursor sparkles (the scene moves to the render thread)
    let objects = scene.object_info();
    let relative_speed_r = relative_speed.clone();
    // song time the play completed (i32::MIN: not yet), for the render thread's scene
    let completed = Arc::new(std::sync::atomic::AtomicI32::new(i32::MIN));
    let completed_r = completed.clone();
    // song time the exit fade began (i32::MIN: not yet): the Player stops updating there (Target Practice's pieces stop moving)
    let frozen = Arc::new(std::sync::atomic::AtomicI32::new(i32::MIN));
    let frozen_r = frozen.clone();
    let mut sparkles = osm_render::sparkles::Sparkles::new(ctx.t0.elapsed().as_secs_f64() * 1000.0);
    let mut sparkle_seen = 0;
    // the draw-list recorder: one call takes the posted snapshot (false: none) and sends its draw list. Multi-threaded (opt-in, like
    // lazer's threading mode) it runs on its own thread; single-threaded the main thread calls it right after posting.
    let render_step = {
        let mut scene = scene;
        let mut sprites = sprites;
        // the shared alpha when failing started
        let mut fail_alpha_from = None::<f32>;
        // the storyboard's textures go up with the next frame, while the Player still loads (the clock starts only once it is ready)
        let mut upload = false;
        // decoded here, off the input thread (the screen is still fading in)
        let img = bg_path.and_then(|p| std::fs::read(p).ok()).and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b))).map(Arc::new);
        let mut bg = osm_render::playbg::PlayBg::new(img, &scene, breaks, vs.dim, no_fun);
        bg.offset = (bg_offset.0 as f32, bg_offset.1 as f32);
        bg.title = title;
        bg.burst_k = if scene.combo_burst { 0.8 } else { 0.4 };
        bg.scale_mode = scale_mode;
        bg.loaded = false;
        let bm_r = Arc::new(bm_r);
        let mut board_load = (sb_r.has_sprites() || !sb_r.videos.is_empty()).then(|| {
            let bm_r = bm_r.clone();
            std::thread::spawn(move || osm_render::storyboard::Board::new(sb_r, &bm_r, &folder_r, skin_dir_r, border, true))
        });
        if board_load.is_none() { board_ready_r.store(true, Relaxed) }
        move || -> bool {
            if board_load.as_ref().is_some_and(|h| h.is_finished()) {
                bg.sb = board_load.take().unwrap().join().ok();
                if let Some(v) = bg.sb.as_mut().and_then(|b| b.video.as_mut()) { v.video.rate = osm_beatmap::score::to_rate(1.0, mods) }
                board_ready_r.store(true, Relaxed);
                upload = true
            }
            if let Ok(sp) = sprites_rx.try_recv() { sprites = sp }
            scene.beatmap_skin = skin_on_r.load(Relaxed);
            scene.mouse_lamps = mouse_lamps_r.load(Relaxed);
            let Some((j, t, fail, bloom, layers, clock, fl, knob, fade)) = slot_r.lock().unwrap().take() else { return false };
            scene.set_interface(interface_r.load(Relaxed), t);
            if let Ok(nb) = reload_rx.try_recv() { scene.reload_map(&nb) }
            scene.update(j);
            if let Some(m) = scene.mania_mut() { m.relative_speed = f64::from_bits(relative_speed_r.load(Relaxed)) }
            scene.completed = Some(completed_r.load(Relaxed)).filter(|&c| c != i32::MIN);
            scene.frozen = Some(frozen_r.load(Relaxed)).filter(|&c| c != i32::MIN);
            scene.layers = layers;
            scene.clock = Some(clock);
            scene.flashlight = fl;
            scene.mod_half = mod_half_r.load(Relaxed);
            scene.knob_scale = knob;
            bg.set_level(f64::from_bits(dim_r.load(Relaxed)), no_fun);
            bg.loaded = load_done_r.load(Relaxed);
            scene.mod_icons_at = Some(f64::from_bits(load_time_r.load(Relaxed))).filter(|t| !t.is_nan()).or(Some(f64::INFINITY));
            if let Some(b) = bg.sb.as_mut() {
                b.enabled = sb_on_r.load(Relaxed);
                b.video_on = video_on_r.load(Relaxed);
                b.step(t0.elapsed().as_secs_f64() * 1000.0, &bm_r, &scene.judged().events);
            }
            bg.set_passing(scene.passing_at(t), t);
            let (w, h) = (size_r.0.load(Relaxed), size_r.1.load(Relaxed));
            if w == 0 || h == 0 { return true }
            // the draw list is recorded here; the main thread (which owns the GL context) only submits it
            let mut cv = play_frame(&scene, &mut bg, &sprites, t, t0.elapsed().as_secs_f64() * 1000.0, (w, h), fail, bloom, fade, mods, f64::from_bits(dim_r.load(Relaxed)),
                f32::from_bits(music_hz_r.load(Relaxed)), &mut fail_alpha_from);
            if std::mem::take(&mut upload) { cv.upload = bg.sb.iter().flat_map(|b| b.images()).cloned().collect() }
            let _ = tx.send(cv);
            true
        }
    };
    let mut renderer = if !multi_threaded(&ctx.opts.borrow().cfg) { Renderer::Inline(Box::new(render_step)) } else {
        let mut step = render_step;
        Renderer::Thread(std::thread::spawn(move || {
            #[cfg(target_os = "cafe")]
            osm_render::cafe::pin_to_core(0);
            while !quit_r.load(Relaxed) { if !step() { std::thread::park_timeout(Duration::from_millis(1)) } }
        }))
    };

    let replaying = replay.is_some();
    // the Auto mod plays the same inputs
    let generated = replay.is_none() && (std::env::var_os("OSM_PLAY_AUTO").is_some() || mods & osm_render::modselect::AUTO != 0);
    // Visual Settings (not with Cinema); it opens at load unless watching, and the song waits while it is open
    let now0 = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    // who plays: Auto's "osu!", a watched score's player, else the cfg name (a replay of this session's own play)
    let watch_online = if replaying { ctx.watch_online.take() } else { (0, false) };
    let replay_player = ctx.watch_player.borrow_mut().take().filter(|_| replaying)
        .unwrap_or_else(|| if mods & osm_render::modselect::AUTO != 0 { "osu!".to_string() } else { ctx.opts.borrow().cfg.str("Username").unwrap_or("").to_string() });
    // the status for bancho: the map's title, MD5, id and mode, and who plays it when watching
    {
        let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
        let title = osm_render::replay_overlay::display_title(m("Artist"), m("Title"), m("Version"), &map_path.file_name().unwrap_or_default().to_string_lossy());
        let md5 = std::fs::read(map_path).map(|b| osm_render::bancho::md5_hex(&b)).unwrap_or_default();
        let watching = (replaying || generated).then(|| replay_player.clone());
        *ctx.now_playing.borrow_mut() = Some((title, md5, m("BeatmapID").trim().parse().unwrap_or(0), mode_n as u8, watching));
    }
    // replay mode's marquee (the replay's player; Auto's is "osu!") and the unranked mods' sprite
    // osmium's Export button: only for a watched replay whose .osr the game has
    let export_osr = ctx.watch_osr.borrow_mut().take().filter(|_| replay.is_some() && osm_render::extras::enabled());
    let mut replay_overlay = {
        use osm_render::modselect::{AUTO, TARGET};
        let name = replay_player.clone();
        let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
        let title = osm_render::replay_overlay::display_title(m("Artist"), m("Title"), m("Version"), &map_path.file_name().unwrap_or_default().to_string_lossy());
        let skin = SkinLookup { beatmap_dir: (!vs.skin_off).then(|| folder.clone()), ..ctx.skin() };
        // the discussion button and its comment box: logged in, on a map with an online id
        let comments = (ctx.opts.borrow().has_login() && m("BeatmapID").trim().parse::<i32>().unwrap_or(0) > 0).then(|| osm_render::replay_overlay::CommentSetup {
            online: replaying && watch_online.1,
            supporter: osm_render::bancho::ME.read().ok().is_some_and(|m| m.as_ref().is_some_and(|m| m.privileges & 4 != 0)),
            show: ctx.opts.borrow().cfg.bool("ShowReplayComments", false) });
        osm_render::replay_overlay::ReplayOverlay::new(&skin, ctx.builtin, (replaying || generated).then_some(name.as_str()), &title, mods & (AUTO | TARGET) != 0 || osm_beatmap::score::custom_rate(mods), comments, export_osr.is_some(), now0)
    };
    // the comment server's answers: the fetched comments, a posted one answered, a picked colour
    let (comment_tx, comment_rx) = mpsc::channel::<CommentReply>();
    let comment_request = |fields: Vec<(&'static str, String)>, reply: fn(Option<String>) -> Option<CommentReply>| {
        let o = ctx.opts.borrow();
        let mut all = vec![("u", o.cfg.str("Username").unwrap_or("").to_string()), ("p", o.password.clone().unwrap_or_default())];
        all.extend(fields);
        let (tx, url) = (comment_tx.clone(), format!("{}/web/osu-comment.php", osm_render::bancho::web("osu")));
        std::thread::spawn(move || { if let Some(r) = reply(post_form(&url, &all)) { let _ = tx.send(r); } });
    };
    let map_ids = { let m = |k: &str| bm.metadata.get(k).map_or(0, |s| s.trim().parse::<i32>().unwrap_or(0)); (m("BeatmapID"), m("BeatmapSetID")) };
    let play_mode = mode_n;
    if replay_overlay.fetch_at_start() {
        comment_request(vec![("b", map_ids.0.to_string()), ("s", map_ids.1.to_string()), ("r", watch_online.0.to_string()), ("m", play_mode.to_string()), ("a", "get".into())],
            |body| body.map(CommentReply::Fetched));
    }
    // the comment box asked for a pause this frame
    let mut want_pause = false;
    let mut was_focused = win.focused();
    // the Collections button's collection.db version and the collection its delete prompt asks about
    let mut coll: (i32, Option<String>) = (osm_assets::game_build(), None);
    // the in-game leaderboard (stable's `InitializeOnlineData`), made once the scores are here: the map's online scores for a ranked (or
    // better) map outside the Local ranking, else its local scores in the play's mode; shown with ScoreboardVisible or when watching,
    // the toggle key's hint above it then
    let make_board = |ctx: &Ctx, now: f64, h: f32| {
        use osm_render::scoreboard::{Ranks, Saved};
        let md5 = std::fs::read(map_path).map(|b| osm_render::bancho::md5_hex(&b)).unwrap_or_default();
        let o = ctx.opts.borrow();
        let rank_type = o.cfg.str("RankType").unwrap_or("Top").to_string();
        let status = ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).map_or(0, |d| d.status);
        // the live row: the watched score's player ("osu!" for Auto), else the sign-in name
        let player = if replaying || generated { replay_player.clone() } else { o.cfg.str("Username").filter(|u| !u.trim().is_empty()).unwrap_or("Guest").to_string() };
        let board = (status >= 4 && rank_type != "Local").then(|| ctx.leaderboards.borrow().boards.get(&(md5.clone(), mode_n as u8)).cloned()).flatten();
        let saved: Vec<Saved> = match board.filter(|b| !b.scores.is_empty()) {
            Some(b) => {
                let row = |e: &osm_render::leaderboard::Entry| Saved { name: e.score.player.clone(), score: e.score.score, max_combo: e.score.max_combo as i32, rank: e.rank, ..Default::default() };
                let own = |e: &osm_render::leaderboard::Entry| Saved { fixed_rank: true, colour: Some([255.0, 69.0, 0.0, 150.0]), ..row(e) };
                let chat = ctx.chat.borrow();
                let mut rows = vec![];
                let mut personal = None;
                for e in &b.scores {
                    // friends' rows are pink
                    if e.score.player != player { rows.push(Saved { colour: chat.friends().contains(&e.user_id).then_some([255.0, 97.0, 175.0, 180.0]), ..row(e) }); continue }
                    // the player's own listed score is their row, unless the Top ranking also sent it as the personal best
                    // shortcut: stable also skips the watched replay's own score (same date); the replay's date isn't kept here
                    if b.personal.as_ref().is_none_or(|p| p.score.score != e.score.score) || rank_type != "Top" { personal = Some(own(e)) }
                }
                let me = o.cfg.str("Username").unwrap_or("");
                if personal.is_none() && (!(replaying || generated) || replay_player != me) {
                    personal = b.personal.as_ref().map(|p| Saved { personal_best: true, ..own(p) });
                }
                rows.extend(personal);
                rows
            }
            // local: the song select list's positions as ranks
            None => std::fs::read(ctx.inst.join("scores.db")).ok().and_then(|b| osm_db::parse_scores(&b).ok())
                .and_then(|(_, maps)| maps.into_iter().find(|m| m.0 == md5)).map(|(_, sc)| sc.into_iter().filter(|s| s.mode as i32 == mode_n).enumerate()
                .map(|(i, s)| Saved { name: s.player, score: s.score, max_combo: s.max_combo as i32, rank: i as i32 + 1, ..Default::default() }).collect()).unwrap_or_default(),
        };
        // rank texts follow the ranking setting itself (an unranked map's local board under Top included)
        let ranks = Ranks { blank_low: !matches!(rank_type.as_str(), "Local" | "Friends"), replay: replaying || generated, auto: generated || mods & osm_render::modselect::AUTO != 0 };
        let visible = replaying || generated || o.cfg.bool("ScoreboardVisible", true);
        let hint = visible.then(|| o.l("Player_ToggleScoreboard").replace("{0}", o.binds.key(TOGGLE_SCOREBOARD)));
        let skin = SkinLookup { beatmap_dir: (!vs.skin_off).then(|| folder.clone()), ..ctx.skin() };
        osm_render::scoreboard::Scoreboard::new(&skin, ctx.builtin, &player, saved, ranks, if mania { (0.0, 135.0) } else if catch { (0.0, 100.0) } else if taiko { (0.0, 264.0) } else { (0.0, 205.0) }, visible, hint, now, h)
    };
    let mut board = None;
    // the play's max combo so far and how many events it has looked at
    let (mut max_combo, mut combo_seen) = (0, 0);
    let instant = ctx.retry_from_play.replace(false);
    // a quick retry / watching a failed play comes straight here (a screen change in stable): the centre message goes
    ctx.notice.borrow_mut().clear(now0);
    // stable's metadata display: once the in-game leaderboard has its scores (at once for a Local ranking or an unranked map; else the
    // map's online scores, asked for unless they're here or coming, and never without a login), "{n} retries and counting..." after
    // more than one retry, and #userlog lines every 10 retries and 50 plays (not while watching)
    let mut retry_text = (ctx.retry_count.get() > 1).then(|| osm_render::retries::RetryCounter::new(ctx.builtin, ctx.opts.borrow().l("Player_RetriesCounting").replace("{0}", &ctx.retry_count.get().to_string())));
    let mut meta_due = {
        let o = ctx.opts.borrow();
        let rank = o.cfg.str("RankType").unwrap_or("Top").to_string();
        let d = ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).map(|d| (d.status, d.ids[1]));
        if d.is_some_and(|d| d.0 >= 4) && rank != "Local" {
            let map = (std::fs::read(map_path).map(|b| osm_render::bancho::md5_hex(&b)).unwrap_or_default(), mode_n as u8);
            let mut lb = ctx.leaderboards.borrow_mut();
            if lb.boards.get(&map).is_some_and(|b| !b.scores.is_empty()) { true } else {
                if o.has_login() && !lb.retrieving(&map) {
                    let file = map_path.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned());
                    let query = osm_render::leaderboard::query(&rank, &map.0, &file, map.1, d.map_or(0, |d| d.1), mods);
                    let delay = if matches!(rank.as_str(), "Friends" | "Country") { 1000.0 } else { 400.0 };
                    lb.request(map, map_path.to_path_buf(), &rank, query, now0 + delay);
                }
                false
            }
        } else { true }
    };
    let meta_shown = |ctx: &Ctx, text: &mut Option<osm_render::retries::RetryCounter>, now: f64| {
        if let Some(t) = text { t.show(now) }
        if replaying || generated { return }
        let (retries, plays) = (ctx.retry_count.get(), ctx.play_count.get());
        let mut o = ctx.opts.borrow_mut();
        let mut lines = vec![];
        if retries > 0 && retries % 10 == 0 {
            let title = ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).map_or(String::new(), |d| d.display_title_full(false));
            lines.push(o.l("Userlog_RetryCount").replace("{0}", &retries.to_string()).replace("{1}", &title).replace("{2}", if mania { "osu!mania" } else if catch { "osu!catch" } else if taiko { "osu!taiko" } else { "osu!" }));
        }
        if plays > 0 && plays % 50 == 0 { lines.push(o.l("Userlog_PlayCount").replace("{0}", &plays.to_string())) }
        for l in lines { ctx.chat.borrow_mut().user_log(&l, &mut o.cfg, now) }
    };
    if meta_due { meta_shown(ctx, &mut retry_text, now0); board = make_board(ctx, now0, h as f32) }
    // Qualified / Loved / lazer-only maps: a warning (not on a retry); only a map whose status is still unknown or pending waits for
    // leaderboard replies to check again (until one gives it a status)
    let status = ctx.status_warning(map_path, now0, h as f32, !instant);
    let mut status_listen = matches!(status, 0 | 2);
    // osmium extra (not in stable): the osu!mania, osu!catch and osu!taiko ports are new, so their plays open with a warning like the Loved one (after it, when shown)
    let mut alpha_notice = ((mania || catch || taiko) && !instant && osm_render::extras::enabled()).then_some(if !instant && matches!(status, 6 | 7) { now0 + 5150.0 } else { now0 });
    // then the DisableMouseButtons reminder and the volume warning, still before the audio loads
    ctx.play_warnings(win);
    // the interface toggle (Shift + Toggle Scoreboard): its own setting under Relax / Autopilot (local play only); hidden, a reminder once per run
    let relaxing = !(replaying || generated) && mods & (osm_render::modselect::RX | osm_render::modselect::AP) != 0;
    let (iface_key, iface_default) = if relaxing { ("ShowInterfaceDuringRelax", false) } else { ("ShowInterface", true) };
    if !ctx.opts.borrow().cfg.bool(iface_key, iface_default) && !relaxing && !ctx.warned_interface.replace(true) {
        let s = { let o = ctx.opts.borrow(); o.l("Player_InterfaceDisabledWarning").replace("{0}", &format!("Shift + {}", o.binds.key(TOGGLE_SCOREBOARD))) };
        ctx.notes.borrow_mut().show(&s, notification::BEIGE, 10000.0, None, now0, h as f32);
    }
    let mut epilepsy = (bm.general.get("EpilepsyWarning").is_some_and(|v| v.starts_with('1')) && !instant)
        .then(|| ctx.skin().find_in("epilepsy", osm_assets::Source::Builtin)).flatten()
        .map(|f| Epilepsy { img: Arc::new(f.img), scale: f.scale, start: now0, out: None });
    let mut visual = (mods & osm_render::modselect::CINEMA == 0).then(|| {
        let o = ctx.opts.borrow();
        let mut v = osm_render::visual::Visual::new(&ctx.skin(), ctx.builtin, o.strings(), vs, sb.has_sprites(), !sb.videos.is_empty(), o.cfg.bool("Video", true),
            replaying || generated, win.get_mouse_pos(), h, now0);
        if !replaying && !generated { v.show(true, instant, now0) }
        v
    });
    // once loaded, stable holds the clock at −lead_in (`Play(-lead_in)`) and starts it after a random 0..600 ms (
    // 0 in replay mode: replays, Auto). `loaded_at`: wall ms the clock starts at
    let (mut started, mut loaded_at): (bool, Option<f64>) = (false, None);
    // the loading spinner (fades in from 1000 ms, out once the map loaded; the song waits for it to go)
    let mut load_spinner = osm_render::beatmap_import::LoadSpinner::new(&ctx.skin(), now0, rng().next_range(0, 4) as usize);
    // Player layer alphas (playfield, scorebar), both 0 at load, and the wall ms they were last stepped at
    let (mut layers, mut layers_t) = ((0.0f32, 0.0f32, 1.0f32), now0);
    // song time -> wall ms since the start (stable's game clock runs the smoke through pauses and at real speed under DT/HT)
    let mut gclock = osm_render::skinned::GameClock::default();
    // The previous track (song select's preview) keeps playing; its volume drops 0.02 per 60 Hz frame (to 0.4 until loaded) and the
    // song waits for it to reach 0 (~833 ms), so the drawer's title peeks after it closes
    let mut preview = ctx.preview.borrow_mut().take();
    let (mut prev_vol, mut prev_t) = (1.0f64, now0);
    // With the drawer opened at load (not a retry from the play) the loader thread sleeps until 1000 ms after it began, so the volume
    // holds at 0.4 until then and the song starts ~1333 ms in. shortcut: the 5000 ms case (spectator Player, map == 6) not ported
    let load_min = if visual.as_ref().is_some_and(|v| v.is_open()) && !instant { now0 + 1000.0 } else { now0 };
    // stable's play clock = the rounded music position minus an offset: 24 ms for maps older than format v5, the map's local and
    // online offsets, minus the universal offset scaled by the playback rate (DT 150 %, HT 75 %), truncated to whole ms
    // the replay speed button's factor: stable's playback rate change goes to the frequency with NC (pitch follows), else the tempo;
    // the offset follows the current rate (stable works it out on every update)
    let ff_rate = std::cell::Cell::new(1.0f64);
    // clicking a speed mod's icon while watching (stable's mod bypass): its factor on the playback rate, kept under the replay speed button's
    let mut bypass_rate = 1.0f64;
    let (map_offset, universal_offset) = {
        let (local, online) = ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).map_or((0, 0), |d| d.offsets);
        let rate = osm_beatmap::score::rate(mods);
        let v4 = if bm.format_version < 5 { 24.0 } else { 0.0 };
        (v4 + (local + online) as f64, ctx.opts.borrow().cfg.num("Offset", 0.0) * rate)
    };
    let clock_offset = || (map_offset - universal_offset * ff_rate.get()).trunc();
    // music engine started at song time `at` / its song time now
    // DT / HT change the tempo (pitch kept, stable's BASS_FX tempo stream), NC the channel frequency (pitch up)
    let (tempo0, freq0) = if mods & osm_render::modselect::NC != 0 { (1.0, osm_beatmap::score::rate(mods)) } else { (osm_beatmap::score::rate(mods), 1.0) };
    let music_speed = || if mods & osm_render::modselect::NC != 0 { (tempo0, freq0 * ff_rate.get()) } else { (tempo0 * ff_rate.get(), freq0) };
    let start_music = |m: Option<Arc<osm_audio::Music>>, at: f64| { let (tempo, freq) = music_speed(); osm_audio::Engine::start_with_speed(m, at + clock_offset(), tempo, freq) };
    let music_time = |e: &osm_audio::Engine| e.song_time().round_ties_even() - clock_offset();
    let mut engine = start_music(None, song_start);
    // pause menu: its sounds and `pause-loop` go through their own stream (the music engine is stopped while paused)
    let mut pause = osm_render::pause::Pause::new(&ctx.skin());
    pause.replay = replaying || generated;
    let sfx = osm_audio::Engine::start(None, 0.0);
    // `pause-loop` while paused / failed: (volume, last update ms). It restarts at volume 0 on each pause and fades in by 0.05 per
    // 60 fps frame while the window is focused, out while it isn't
    let mut pause_loop: Option<(f32, f64)> = None;
    // the pause screen's keyboard-selection hover and the retry click are stable's only centred play sounds here (the rest are positional)
    let play_ui = |alts: &[&str]| if let Some(s) = alts.iter().find_map(|n| ctx.bank.named(n)) {
        let pan = if matches!(alts.first(), Some(&("pause-hover" | "pause-retry-click"))) { 0.0 } else { ctx.ui_pan.get() };
        ctx.ui_sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan }])
    };
    // song time frozen at the pause; the clock never goes below the start (stable `Play(-lead_in)`) or, after a resume, the pause; song time of the last pause; retry chosen
    let (mut paused_at, mut floor, mut last_pause, mut retry): (Option<f64>, f64, Option<f64>, bool) = (None, song_start, None, false);
    // ms of the last quick-retry step
    let mut retry_last = f64::NAN;
    // live cursor while paused (window px, wall ms), last frame's buttons for click edges
    let (mut hist, mut prev_buttons): (Vec<Input>, i32) = (vec![], 0);
    // Nightcore's drum track (samples decoded now, not at their first beat)
    let mut nightcore = (mods & osm_render::modselect::NC != 0).then(|| { bank.preload(&["nightcore-kick", "nightcore-finish", "nightcore-clap", "nightcore-hat"]); osm_audio::NightcoreBeat::new(&bm) });
    // the Flashlight overlay (not with Cinema, which draws no ruleset layers) and the wall ms of its last step
    let (mut flashlight, mut fl_t) = ((mods & osm_render::modselect::FL != 0 && !cinema && !mania).then(|| osm_render::flashlight::Flashlight::new((w as f32, h as f32))), now0);
    // the play was in a break last frame
    let mut was_break = false;
    // Easy's recovery in progress (display HP, wall ms of its last step, start of the knob's current 150 ms pulse) and the lives seen used
    let mut recovery: (Option<(f32, f64, f64)>, usize) = (None, 0);
    // stable's Player.Passed: 200 ms past the last object's end, not while Easy's recovery runs; sticky
    // and its wall ms: on completion the HP bar fades out over 100 ms on its own (the rest of the HUD follows the playfield fade)
    let (mut passed, mut passed_at) = (false, f64::INFINITY);
    // the knob's scale in that pulse (1.2 -> 0.8, staying at 0.8 between pulses)
    let knob = |r: &Option<(f32, f64, f64)>, now: f64| r.map(|(_, _, p)| 1.2 - 0.4 * ((now - p) / 150.0).clamp(0.0, 1.0) as f32);
    let mut sched = osm_audio::Scheduler::new(&bm);
    sched.cinema = cinema;
    sched.sample_rate = osm_audio::samples_rate(&bm, mods);
    // OSM_PLAY_AUTO=1: perfect-play inputs instead of the mouse (smoke test / demo); a replay's recorded inputs likewise
    let auto = replay.filter(|r| !r.is_empty()).or_else(|| generated.then(|| if mania { osm_beatmap::mania::judge::auto_inputs(session.mania_notes(), start_at) }
        else if catch { osm_beatmap::catch::judge::auto_inputs(session.catch_objects(), mods, catcher_width, start_at) }
        else if taiko { osm_beatmap::taiko::judge::auto_inputs(session.taiko_objects(), mods, start_at) } else { osm_beatmap::judge::auto_inputs(&bm, mods, start_at) }));
    // played back frame by frame like stable's replay playback (the judge takes each frame at its time)
    if let Some(au) = &auto { session.replay = true; session.generated = generated; for &f in au { session.push(f) } }
    let (mut last_in, mut last_loops) = ((f32::NAN, f32::NAN, 0, i32::MIN), Instant::now());
    // the replay and score frames saved with a local score; a mania frame carries the key value of the held columns
    let mut rec = scores::Recorder::default();
    // GameBase's 60 Hz flag, ticked once per update: the live judge's spinner scoring and the recorder's replay frames share it
    let mut sixty_clock = osm_beatmap::judge::SixtyClock::default();
    let mania_stage = mania_opts.as_ref().map(|o| o.stage(&bm, mods));
    let (mut done, mut fail): (bool, Option<Fail>) = (false, None);
    let mut watch_failed = false;
    // combo-burst / combo-break sounds: events scanned, bursts played, next `comboburst-N`
    let mut burst = (0usize, 0usize, 0u32);
    // skin.ini CustomComboBurstSounds and the combo it last checked
    let mut custom_burst = (ctx.sprites().ini.int_list("CustomComboBurstSounds"), -1);
    // the combo-burst sounds decoded now, not at their first burst: `comboburst`, `comboburst-N` up to the first missing one and every custom index
    ctx.bank.preload(&["comboburst"]);
    for from in (0..).step_by(8) {
        let names: Vec<String> = (from..from + 8).map(|i| format!("comboburst-{i}")).collect();
        ctx.bank.preload(&names.iter().map(String::as_str).collect::<Vec<_>>());
        if from + 8 >= custom_burst.0.len() && names.iter().any(|n| ctx.bank.named(n).is_none()) { break }
    }
    // (catch has no spinner objects: its spinners are banana showers)
    let mut spinner_spans = if catch || taiko { vec![] } else { osm_beatmap::judge::spinner_spans(&bm) };
    // mania sounds played so far
    let mut mania_sounds = 0usize;
    // catch results whose sounds were played
    let mut catch_sounds = 0usize;
    // taiko: drum presses and results whose sounds were played; the map is a taiko map (its folder's taiko samples count)
    let (mut taiko_drums, mut taiko_results) = (0usize, 0usize);
    // taiko: the drum keys down and the mouse sides held at the last update (for the instant presses)
    let mut taiko_prev = ([false; 4], 0i32);
    let taiko_native = map_mode == 1;
    // section pass / fail sound: next break to judge, (song time due, pass) of the pending one
    let mut section: (usize, Option<(i32, bool)>) = (0, None);
    // countdown sounds still to play (time, sample, fallback), played within 400 ms of their time like stable's sample events
    // (Target Practice's countdown is silent: it counts every beat from its "3" instead, with the last beat counted so far)
    let mut countdown_sounds: Vec<(i32, &str, Option<&str>)> = osm_render::countdown::Countdown::new(&bm).filter(|_| bm.target.is_none()).map_or(vec![], |c| c.sounds().to_vec());
    let mut target_count = osm_render::countdown::Countdown::new(&bm).filter(|_| bm.target.is_some()).map(|c| (c.go - 3 * c.beat, i32::MIN));
    let countdown_fallback = bank.map_file("count3s").or_else(|| ctx.bank.named("count3s")).is_none();
    // Player's pass state, song time storyboard samples were played up to, their decoded files
    let (mut passing, mut sb_last) = (true, i32::MIN);
    let mut sb_played = vec![false; sb.samples.len()];
    let mut sb_samples: std::collections::HashMap<String, Option<Arc<osm_audio::Sample>>> = Default::default();
    let mut samples_load = Some({
        let (paths, folder) = (sb.samples.iter().map(|x| x.path.clone()).collect::<Vec<_>>(), folder.clone());
        std::thread::spawn(move || {
            let mut m: std::collections::HashMap<String, Option<Arc<osm_audio::Sample>>> = Default::default();
            for p in paths { m.entry(p).or_insert_with_key(|p| osm_render::storyboard::find_ci(&folder, p).and_then(|p| std::fs::read(p).ok()).and_then(|b| osm_audio::decode(&b)).map(Arc::new)); }
            m
        })
    });
    // the play was completed and the ranking screen is due (3000 ms after the last object's end)
    let mut to_rank = false;
    // the song time when the play ended, and whether input came in once loaded (stable: a key press, or a click on a circle;
    // shortcut: any click counts here)
    let (mut exit_song, mut flags, mut flag_keys, mut vis_dirty) = (0i32, osm_render::play_flags::PlayFlags::default(), 0i32, false);
    let (mut frames, mut iters, mut stat) = (0u32, 0u32, Instant::now());
    let verbose = std::env::var_os("OSM_PLAY_STATS").is_some();
    // the last posted snapshot not presented yet (wall ms); latency sums (snapshot→submit, submit+swap, frames)
    let (mut posted_at, mut lat): (Option<f64>, (f64, f64, u32)) = (None, (0.0, 0.0, 0));
    let quit_at: i32 = std::env::var("OSM_PLAY_QUIT_AT").ok().and_then(|v| v.parse().ok()).unwrap_or(i32::MAX); // test hook: leave at this song time
    ctx.fade_in();
    let mut outro = ctx.outro.borrow_mut().take();
    // mania's game cursor: (hidden, since (wall ms), alpha then)
    let mut mania_cursor = (false, ctx.t0.elapsed().as_secs_f64() * 1000.0, 1.0f32);
    // catch: wall ms of the last judged update (the catcher moves by real time), the move / dash keys last recorded
    let (mut catch_last, mut catch_important): (Option<f64>, i32) = (None, 0);
    // idle cursor: ms still, last mouse position, last update (wall ms)
    let mut idle = (0.0, (f32::NAN, f32::NAN), ctx.t0.elapsed().as_secs_f64() * 1000.0);
    // Esc pauses (leaves once failed / finished / auto, or with the quit hook); the play ends once the screen is black
    while win.is_open() && !ctx.faded() {
        ctx.paused.set(paused_at.is_some());
        win.update();
        // closing the window leaves to song select (Play case)
        if win.take_close_request() { (retry, to_rank) = (false, false); ctx.fade_out(true) }
        // a dropped skin leaves for the menu (→ Menu); packages only show a centre box here
        ctx.watch_songs(win, false);
        ctx.poll_import(win, None);
        if let Some(at) = alpha_notice {
            let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
            if now >= at {
                alpha_notice = None;
                let text = "This ruleset is in alpha\nIt may not have full parity with the original game\nPlease report any issues on GitHub";
                ctx.notice.borrow_mut().show_kind(text, 5000.0, now, h as f32, osm_render::notice::Kind::Warning);
            }
        }
        // a leaderboard reply for this map runs the status warning again while the status was unknown / pending, and brings the
        // metadata display when it waited for it
        if ctx.poll_leaderboards(h as f32).iter().any(|p| p == map_path) {
            let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
            if status_listen { status_listen = matches!(ctx.status_warning(map_path, now, h as f32, !instant), 0 | 2) }
            if !std::mem::replace(&mut meta_due, true) { meta_shown(ctx, &mut retry_text, now); if board.is_none() { board = make_board(ctx, now, h as f32) } }
        }
        let dropped = win.take_dropped();
        if ctx.open_files(win, &dropped, Screen::Play) == Goto::Menu { (retry, to_rank) = (false, false); ctx.to_menu.set(true); ctx.fade_out(true) }
        if ctx.preview_play.borrow().is_some() && !ctx.fading_out() { (retry, to_rank) = (false, false); ctx.fade_out(true) }
        iters += 1;
        let wall = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        let t = paused_at.or_else(|| fail.as_ref().map(|f| f.song_at(wall))).unwrap_or_else(|| if started { music_time(&engine).max(floor) } else { song_start }).floor() as i32;
        exit_song = t;
        if loaded_at.is_some() && win.first_xna_pressed().is_some() { flags.key_pressed() }
        let fail_ticks = fail.as_ref().map_or(0.0, |f| f.anim(wall));
        let (span_from, span_to) = session.active_span();
        // stable's `Player.Playing`, which also holds while watching (the replay cursor follows the frames); `ctx.playing` leaves watching out
        let active_play = started && (span_from..=span_to).contains(&t) && fail.is_none() && (paused_at.is_none() || !pause.menu()) && !done && t <= session.t_end - 300
            && !bm.breaks.iter().any(|b| (b.0..=b.1).contains(&t));
        ctx.playing.set(active_play && !(replaying || generated));
        // the window gaining / losing focus (minimised, alt-tabbed): an active play pauses (not in multiplayer, which isn't ported), and
        // the pause screen's Retry / Back are locked while it is away
        // raised (eased) while the window has focus; losing it puts the screen's own brightness back at once (no bright desktop behind an alt-tab)
        if win.focused() { osm_render::brightness::set_lift(lift_to) } else { osm_render::brightness::restore() }
        if win.focused() != was_focused {
            was_focused = win.focused();
            // (stable: unpaused and not playing, nothing happens)
            if pause.menu() || ctx.playing.get() {
                if !pause.menu() && !was_focused { want_pause = true }
                pause.window_active(was_focused, wall);
            }
        }
        let unpausing = paused_at.is_some() && pause.active() && !pause.menu();
        ctx.chat_play.set((skip_boundary > 0 && t < skip_boundary || outro_skip.0, (paused_at.is_some() || recovery.0.is_some()) && !unpausing));
        // cfg Shaders (the bloom renderer), off while paused
        let bloom = paused_at.is_none() && ctx.opts.borrow().cfg.bool("Shaders", false);
        let (nw, nh) = win.get_size();
        if (nw, nh) != (w, h) {
            (w, h) = (nw, nh);
            size.0.store(w, Relaxed);
            size.1.store(h, Relaxed);
        }
        ctx.screen.set(Screen::Play);
        let taken = ctx.volume(win, volume::Mode::Play, &sfx, &bank);
        // the replay overlay: its buttons (F = the speed button; they take clicks only once drawn, from the load), the comment box
        // (it has the keyboard while focused: no H / F / Esc for the game then)
        let typing = replay_overlay.typing();
        if (replaying || generated) && !taken.keys && !typing && win.is_key_pressed(Key::KeyH) { replay_overlay.toggle() }
        {
            use osm_render::replay_overlay::{Button, Event};
            let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
            for r in comment_rx.try_iter() {
                match r {
                    CommentReply::Fetched(body) => replay_overlay.comments_arrived(&osm_render::replay_overlay::parse_comments(&body), h as f32),
                    CommentReply::Sent => {
                        replay_overlay.comment_sent();
                        ctx.notes.borrow_mut().show("Your comment has been submitted!", [255, 165, 0], 3000.0, None, now, h as f32);
                    }
                    CommentReply::Colour(c) => replay_overlay.set_colour(c),
                    // osmium's own: stable always has the Windows colour dialog
                    CommentReply::NoPicker => ctx.notes.borrow_mut().show("No colour picker found. Install zenity or kdialog to pick a comment colour.", [255, 0, 0], 4000.0, None, now, h as f32),
                }
            }
            let input = osm_render::replay_overlay::In { mouse: (loaded_at.is_some() && !taken.mouse).then(|| win.get_mouse_pos()), buttons: if taken.mouse { 0 } else { win.mouse_buttons() },
                edits: if taken.keys || loaded_at.is_none() { &[] } else { win.edits() }, song: t, paused: pause.menu(), size: (w, h), cinema };
            let mut events = if loaded_at.is_some() { replay_overlay.update(now, &input) } else { vec![] };
            let typing = typing || replay_overlay.typing();
            if (replaying || generated) && !taken.keys && !typing && win.is_key_pressed(Key::KeyF) { events.push(Event::Clicked(Button::Speed)) }
            // the music's position before a playback rate change this frame (restarted there at the new rate below)
            let mut retempo = None;
            // while watching, the mod icons are clickable: Flashlight / the speed mods toggle off and on ("bypassed": the icon at half
            // alpha, the light at 0.4 and its slider dimming lighter, the speed undone). A click while the icon still pops in finds it
            // short of full alpha, so it takes the switching-back-on path: the light stays full, a speed mod speeds up once more.
            let mouse_press = [MouseButton::Left, MouseButton::Right].iter().any(|&b| win.is_mouse_pressed(b));
            if let (true, true, false, Some(at)) = (replaying || generated, mouse_press, taken.mouse, Some(f64::from_bits(load_time.load(Relaxed))).filter(|t| !t.is_nan())) {
                let (mx, my) = win.get_mouse_pos();
                let r = h as f32 / 480.0;
                if let Some((bit, popping)) = osm_render::skinned::mod_icon_at(&ctx.sprites.borrow(), mods, now - at, (mx / r, my / r), w as f32 / r) {
                    osm_render::click::landed();
                    let half = mod_half.load(Relaxed) & bit != 0;
                    let bypass = !popping && !half;
                    use osm_render::modselect::{DT, FL, HT, NC};
                    let speed = match bit { b if b == DT || b == NC => Some(1.5), b if b == HT => Some(0.75), _ => None };
                    if speed.is_some() || bit == FL {
                        if !popping { mod_half.fetch_xor(bit, Relaxed); }
                        if let Some(k) = speed {
                            if loaded_at.is_some() { retempo = Some(started.then(|| paused_at.unwrap_or_else(|| music_time(&engine).max(floor)))) }
                            bypass_rate *= if bypass { 1.0 / k } else { k };
                            ff_rate.set(replay_overlay.speed().factor() * bypass_rate);
                        }
                    }
                }
            }
            for e in events {
                match e {
                    Event::Clicked(Button::End) if !ctx.fading_out() => { (retry, to_rank) = (false, false); ctx.fade_out(true) }
                    Event::Clicked(Button::Export) => if let Some(osr) = &export_osr {
                        let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
                        let title = osm_render::replay_overlay::display_title(m("Artist"), m("Title"), m("Version"), &map_path.file_name().unwrap_or_default().to_string_lossy());
                        ctx.start_render(osr, &title, &replay_player, h as f32);
                    },
                    Event::Clicked(Button::Speed) if loaded_at.is_some() => {
                        retempo = Some(started.then(|| paused_at.unwrap_or_else(|| music_time(&engine).max(floor))));
                        ff_rate.set(replay_overlay.next_speed().factor() * bypass_rate);
                    }
                    Event::Clicked(Button::Collections) => {
                        let db = std::fs::read(ctx.inst.join("collection.db")).ok().and_then(|b| osm_db::parse_collections(&b).ok());
                        coll.0 = db.as_ref().map_or(osm_assets::game_build(), |c| c.0);
                        let sets = ctx.sets.borrow();
                        if let Some(d) = sets.iter().flatten().find(|d| d.path == map_path) {
                            let set = sets.iter().flatten().filter(|x| x.path.parent() == d.path.parent()).map(map_md5).collect();
                            let library = sets.iter().flatten().map(|x| x.md5.clone()).filter(|m| !m.is_empty()).collect();
                            let target = osm_render::collections::Target { md5: map_md5(d), set, title: d.display_title_full(false), set_title: display_name(d) };
                            ctx.collections.borrow_mut().show(now, db.map(|c| c.1).unwrap_or_default(), library, target, ctx.opts.borrow().strings());
                        }
                    }
                    Event::Clicked(_) => {}
                    Event::Pause => want_pause = true,
                    Event::Unpause => if pause.unpause(now) { pause_loop = None; sfx.loops(vec![]) },
                    Event::Fetch => comment_request(vec![("b", map_ids.0.to_string()), ("s", map_ids.1.to_string()), ("r", watch_online.0.to_string()), ("m", play_mode.to_string()), ("a", "get".into())],
                        |body| body.map(CommentReply::Fetched)),
                    // stable reports the submission on any answer, an error included
                    Event::Post { target, text, colour, time } => comment_request([("s", map_ids.1.to_string()), ("b", map_ids.0.to_string()), ("m", play_mode.to_string()),
                        ("r", watch_online.0.to_string()), ("target", target.name().to_string())].into_iter().chain(colour.map(|c| ("f", c)))
                        .chain([("a", "post".to_string()), ("starttime", time.to_string()), ("comment", text)]).collect(), |_| Some(CommentReply::Sent)),
                    Event::PickColour => if ctx.fullscreen.get() {
                        ctx.notes.borrow_mut().show("Exit fullscreen mode to use the colour pick feature.", [255, 0, 0], 2000.0, None, now, h as f32);
                    } else {
                        let tx = comment_tx.clone();
                        std::thread::spawn(move || match pick_colour() {
                            Ok(Some(c)) => { let _ = tx.send(CommentReply::Colour(c)); }
                            Ok(None) => {}
                            Err(()) => { let _ = tx.send(CommentReply::NoPicker); }
                        });
                    },
                    Event::ShowComments(on) => ctx.opts.borrow_mut().cfg.set("ShowReplayComments", if on { "1" } else { "0" }.into()),
                    Event::Notice(text, ms) => ctx.notice.borrow_mut().show(&text, ms, now, h as f32),
                    Event::Sound(n) => play_ui(&[n]),
                }
            }
            if let Some(at) = retempo {
                match fail.as_mut() {
                    // failing: the tempo changes under the fail's frequency drop (with NC the frequency changes, and the next
                    // drop step sets its own again); the fail menu has the music stopped
                    Some(f) => if paused_at.is_none() && mods & osm_render::modselect::NC == 0 {
                        let at = f.retempo(now, music_speed().0);
                        engine = start_music(music.clone(), at);
                        engine.music_rate(f.freq_ratio());
                    }
                    // the music restarts where it is at the new speed (paused: and stays paused)
                    None => if let Some(at) = at { engine = start_music(music.clone(), at); floor = at; if paused_at.is_some() { engine.pause(true) } }
                }
            }
            if let Some(tip) = replay_overlay.tooltip() { ctx.tip.borrow_mut().set(Some(tip), now) }
            // the collections dialog opened here: its changes are saved now (song select reads collection.db again when it comes back)
            if let Some(id @ ("coll-delete-yes" | "coll-delete-no")) = ctx.dialog_pick.get().filter(|_| coll.1.is_some()) {
                ctx.dialog_pick.set(None);
                let mut cd = ctx.collections.borrow_mut();
                if let Some(name) = coll.1.take().filter(|_| id == "coll-delete-yes") { cd.remove(&name) }
                cd.reopen(now);
            }
            if coll.1.is_some() && !ctx.dialogs.borrow().active() { coll.1 = None }
            let events = if replaying || generated { ctx.collections.borrow_mut().take_events() } else { vec![] };
            for e in events {
                use osm_render::collections::Event;
                match e {
                    Event::Changed => save_collections(ctx, coll.0, &ctx.collections.borrow().collections, h as f32),
                    Event::Notice(t) => ctx.notice.borrow_mut().show(&t, 1500.0, now, h as f32),
                    Event::AskDelete(name) => {
                        let o = ctx.opts.borrow();
                        use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
                        ctx.dialogs.borrow_mut().show(Dialog::new(o.l("CollectionDialog_ConfirmDeleteCollection").replace("{0}", &name))
                            .opt(o.l("General_Confirm"), YELLOW_GREEN, Some("coll-delete-yes")).opt(o.l("General_Cancel"), ORANGE_RED, Some("coll-delete-no")));
                        coll.1 = Some(name);
                    }
                    Event::Closed => {}
                }
            }
        }
        let typing = typing || replay_overlay.typing();
        ctx.music_level(Some(&engine));
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        let (mx, my) = win.get_mouse_pos();
        // leaving break mode while playing (not watching) clears the centre message: when the first object starts to approach
        // (so the Loved / Qualified warning goes then) and when a break ends
        let in_break = bm.breaks.iter().any(|b| (b.0..=b.1).contains(&t));
        let break_mode = in_break || !(span_from..=span_to).contains(&t);
        if was_break && !break_mode && loaded_at.is_some() && !(replaying || generated) { ctx.notice.borrow_mut().clear(now) }
        was_break = break_mode;
        // the game cursor (window px; the replay's while watching / Auto) and the replay frame's keys (None: live input)
        // (mania's frames hold column keys, not positions: its cursor is the mouse)
        // (catch's are the catcher's x: its cursor is the mouse too)
        // (taiko's frames hold the drum keys: its cursor is the mouse too)
        let (cursor, replay_keys) = match auto.as_deref().filter(|a| !a.is_empty() && !mania && !catch && !taiko) {
            Some(a) => {
                let k = a.partition_point(|i| i.t <= t);
                let (x, y) = match (k.checked_sub(1).map(|i| a[i]), a.get(k)) {
                    (Some(p), Some(n)) if n.t > p.t => { let f = (t - p.t) as f32 / (n.t - p.t) as f32; (p.x + (n.x - p.x) * f, p.y + (n.y - p.y) * f) }
                    (Some(p), _) => (p.x, p.y),
                    (None, n) => n.map_or((256.0, 192.0), |n| (n.x, n.y)),
                };
                let r = h as f32 / 480.0;
                (((w as f32 - 512.0 * r) / 2.0 + x * r, (h as f32 - 384.0 * r) / 4.0 * 3.0 - 16.0 * r + y * r), Some(k.checked_sub(1).map_or(0, |i| a[i].keys)))
            }
            None => ((mx, my), None),
        };
        // Flashlight follows the game cursor, every frame from the load
        if let Some(fl) = flashlight.as_mut() {
            let combo = session.events().last().map_or(0, |e| e.combo);
            fl.size = (w as f32, h as f32);
            // catch: on the catcher (no easing), sized by its own combo steps
            match session.catcher() {
                Some(c) => { let r = h as f32 / 480.0; fl.step_catch(now - fl_t, ((w as f32 - 512.0 * r) / 2.0 + c.x * r, (h as f32 - 384.0 * r) / 4.0 * 3.0 + osm_beatmap::catch::PLATE_Y * r), combo, in_break, paused_at.is_some()) }
                // taiko: fixed at (208, 208) on the playfield (its black cover right of x 640 is the scene's)
                None if taiko => { let r = h as f32 / 480.0; fl.step(now - fl_t, ((w as f32 - 512.0 * r) / 2.0 + 208.0 * r, (h as f32 - 384.0 * r) / 4.0 * 3.0 + 208.0 * r), combo, in_break, false, paused_at.is_some()) }
                None => fl.step(now - fl_t, cursor, combo, in_break, !session.open_follow().is_empty(), paused_at.is_some()),
            }
        }
        fl_t = now;
        // idle cursor (Player, ruleset): outside active play the time the mouse moved
        // < 10 px per update adds up; idle after 1000 ms, while not paused, the Visual Settings drawer retracted (or absent) and no dialog open
        // (active play is stable's `Playing`: not in a break either, so a still mouse hides there too)
        let active = ctx.playing.get();
        if !active {
            idle.0 = if (mx - idle.1.0).hypot(my - idle.1.1) < 10.0 { idle.0 + (now - idle.2) } else { 0.0 };
            idle.1 = (mx, my);
        }
        idle.2 = now;
        ctx.ripple_play.set((!active && idle.0 > 1000.0 && paused_at.is_none() && visual.as_ref().is_none_or(|v| v.hidden()) && !ctx.dialogs.borrow().open(), replaying || generated));
        // The Pause binding or Esc
        let (left, right, smoke, pause_key) = { let b = &ctx.opts.borrow().binds; (b.key(OSM_LEFT), b.key(OSM_RIGHT), b.key(OSM_SMOKE), b.key(PAUSE)) };
        // the game keys click like the mouse buttons (not while watching: the replay's presses don't click)
        if !(replaying || generated) { osm_render::click::game(win.is_xna_down(left) || win.is_xna_down(right), win.is_xna_pressed(left) || win.is_xna_pressed(right)) }
        // (not while the chat has the keyboard: there Esc only closes it; F-keys still get through, so an F-key Pause binding works)
        let f_key = pause_key.strip_prefix('F').is_some_and(|n| n.parse::<u32>().is_ok());
        let esc = !typing && (!ctx.opts_took.get() && win.is_key_pressed(Key::Escape) || (!ctx.opts_took.get() || f_key) && win.is_xna_pressed(pause_key))
            // middle click: only a pause request, not in replays, with MouseDisableWheel off (and mouse buttons enabled)
            || win.is_mouse_pressed(MouseButton::Middle) && !taken.mouse && started && !done && auto.is_none() && !pause.active()
                && { let c = &ctx.opts.borrow().cfg; !c.bool("MouseDisableWheel", false) && !c.bool("MouseDisableButtons", false) };
        if let Some(v) = visual.as_mut() {
            let vi = osm_render::visual::In { mouse: (mx, my), left: !taken.mouse && win.mouse_buttons() & 3 != 0, size: (w, h), started, paused: pause.menu(),
                replay: replaying || generated, skip_hovered: skip.as_ref().is_some_and(|s| s.hovered()) };
            let (sounds, changes) = v.update(now, &vi);
            // the slider's sound goes through the UI sound throttle, the checkbox's does not
            for (n, p) in sounds { let (n, pan) = ctx.ui_voice(n); if let Some(s) = ctx.bank.named(n).filter(|_| n != "sliderbar" || ctx.ui_sound()) { ctx.ui_sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s: Arc::new(s.pitched(p)), vol: 1.0, pan }]) } }
            use osm_render::visual::Change;
            for c in &changes {
                match c {
                    Change::Dim => dim.store(v.s.dim.to_bits(), Relaxed),
                    Change::Storyboard => sb_on.store(!v.s.storyboard_off, Relaxed),
                    // the video shows / hides at once (stable bypasses its sprite), after the start with the restart notice as well
                    Change::Video => {
                        video_on.store(!v.s.video_off && ctx.opts.borrow().cfg.bool("Video", true), Relaxed);
                        if started { let s = ctx.opts.borrow().l("FunSpoiler_Restart"); ctx.notice.borrow_mut().show(&s, 1000.0, now, h as f32) }
                    }
                    // Before the start the map reloads with them (sprites, colours, hitsounds), after it a notice
                    Change::Skin | Change::Hitsounds if started => { let s = ctx.opts.borrow().l("FunSpoiler_Restart"); ctx.notice.borrow_mut().show(&s, 1000.0, now, h as f32) }
                    Change::Skin => {
                        skin_on.store(!v.s.skin_off, Relaxed);
                        map_sprites_load = None;
                        if v.s.skin_off { play_sprites = ctx.sprites(); let _ = sprites_tx.send(play_sprites.clone()); }
                        else if map_has_images { map_sprites_load = Some(load_map_sprites()) }
                    }
                    Change::Hitsounds => { bank = osm_audio::Bank::new(map_path.parent().filter(|_| !v.s.hitsounds_off), ctx.sample_dir.borrow().as_deref(), ctx.builtin); bank.preload_map(&bm) }
                }
            }
            if !changes.is_empty() {
                // the played map now has its own settings; the set's other difficulties take its flags (the video's only with the Video
                // option on) but keep using the options until they're changed there too
                let video = ctx.opts.borrow().cfg.bool("Video", true);
                for d in ctx.sets.borrow_mut().iter_mut().flatten().filter(|d| d.path.parent() == Some(folder.as_path())) {
                    let mine = d.path == map_path;
                    d.db_visual = [v.s.hitsounds_off, v.s.skin_off, v.s.storyboard_off, if mine || video { v.s.video_off } else { d.db_visual[3] }, mine || d.db_visual[4]];
                }
                vis_dirty = true;
                if changes.contains(&Change::Dim) && v.s.dim != ctx.opts.borrow().cfg.num("DimLevel", 80.0) { ctx.dim_level.borrow_mut().insert(folder.clone(), v.s.dim as i32); }
            }
            *ctx.play_tip.borrow_mut() = v.tooltip();
        }
        if music_load.as_ref().is_some_and(|h| h.is_finished()) {
            music = music_load.take().unwrap().join().ok().flatten();
            if music.is_none() { eprintln!("warning: no music decoded (unreadable or missing AudioFilename)") }
            if let Some(m) = &music { music_hz.store((m.native_hz() as f32).to_bits(), Relaxed) }
            // stable's loader ends spinners 50 ms before the track's end; the song has not started, so judging restarts on the clamped map
            let clamped = music.as_ref().is_some_and(|m| match target_src.as_mut() {
                // Target Practice: stable clamps before its circles are made (the last object's end bounds them)
                Some((src, seed, height)) => src.clamp_spinner_ends(m.len_ms() as i32) && session.events().is_empty() && { bm = osm_beatmap::target::generate(src, mods, *seed, *height); true },
                None => bm.clamp_spinner_ends(m.len_ms() as i32),
            });
            if clamped && session.events().is_empty() {
                session = Session::new(&bm, mods, Opts { window_height: h as u32, replay_to_end: ctx.replay_to_end.get(), mania: mania_opts, catch: catch_opts, taiko, ..Opts::default() });
                frames_sent = 0;
                if let Some(au) = &auto { session.replay = true; session.generated = generated; for &f in au { session.push(f) } }
                sched = osm_audio::Scheduler::new(&bm);
                sched.cinema = cinema;
                sched.sample_rate = osm_audio::samples_rate(&bm, mods);
                spinner_spans = osm_beatmap::judge::spinner_spans(&bm);
                let _ = reload_tx.send(bm.clone());
            }
            // without its audio stable's Player leaves for song select ("can't load audio")
            if music.is_none() {
                let (now, h) = (ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
                ctx.notes.borrow_mut().show_default(&ctx.opts.borrow().l("Player_CantLoadAudio"), now, h);
                (retry, to_rank) = (false, false);
                ctx.fade_out(true);
            }
        }
        if samples_load.as_ref().is_some_and(|h| h.is_finished()) { sb_samples = samples_load.take().unwrap().join().unwrap_or_default() }
        if skip_load.as_ref().is_some_and(|h| h.is_finished()) { if let (Ok(f), Some(sk)) = (skip_load.take().unwrap().join(), skip.as_mut()) { sk.set_frames(f, framerate) } }
        // a resize across the high-resolution threshold reloads the textures, in play too (stable's `TextureManager.Reload`)
        if ctx.hires.get() != ctx.hires_applied.get() {
            ctx.reskin();
            if skin_on.load(Relaxed) && map_has_images { map_sprites_load = Some(load_map_sprites()) } else { play_sprites = ctx.sprites(); let _ = sprites_tx.send(play_sprites.clone()); }
        }
        if map_sprites_load.as_ref().is_some_and(|h| h.is_finished()) {
            if let Some(sp) = map_sprites_load.take().unwrap().join().ok().flatten() { play_sprites = sp.clone(); let _ = sprites_tx.send(sp); }
        }
        let loaded = music_load.is_none() && samples_load.is_none() && map_sprites_load.is_none() && skip_load.is_none() && board_ready.load(Relaxed) && now >= load_min;
        if loaded { load_spinner.load_complete(now) }
        if prev_vol > if loaded { 0.0 } else { 0.4 } { prev_vol -= 0.02 * (now - prev_t) * 60.0 / 1000.0 }
        prev_t = now;
        if let Some(e) = &mut preview { if prev_vol <= 0.0 { e.stop(); preview = None } else { e.music_volume(prev_vol as f32) } }
        if loaded_at.is_none() && loaded && prev_vol <= 0.0 && load_spinner.gone(now) && !visual.as_ref().is_some_and(|v| v.is_open()) {
            loaded_at = Some(now + if replaying || generated { 0.0 } else { rng().next_range(0, 600) as f64 });
            // a replay with mods: its buttons move down for the mod icons
            if mods != 0 { replay_overlay.push_down(now) }
            // stable's load completion: the storyboard takes over the background here, before the start jitter
            load_done.store(true, Relaxed);
            load_time.store(now.to_bits(), Relaxed);
        }
        if !started && loaded_at.is_some_and(|at| now >= at) {
            started = true;
            engine = start_music(music.clone(), song_start);
        }
        let drawer_open = visual.as_ref().is_some_and(|v| v.is_open());
        // stable's break mode (also before the first object's approach and after the last object), and the lead-in before the audio
        let no_pause_wait = break_mode || t < 0 || replaying || generated;
        // the boss key's pause request: the pause toggle without Esc's other uses (dropped before the audio starts, as in stable)
        // (the comment box's focus asks for the same toggle)
        let boss = (ctx.boss_pause.take() || std::mem::take(&mut want_pause)) && started && !done && fail.is_none() && paused_at.is_none();
        if !pause.active() && !ctx.fading_out() {
            // Esc while failing: frequency 300, so the menu opens two ticks later
            if let Some(f) = fail.as_mut().filter(|_| esc) { f.freq = 300.0 }
            // While the Player is still loading Esc goes straight to song select; in the 0..600 ms wait after the load the pause request
            // is dropped (stable consumes it before its audio setup has run)
            // Esc once passed goes to the results (stable's DoPass), not back to song select
            else if esc && passed && fail.is_none() { to_rank = !cinema; ctx.fade_out(true) }
            // Target Practice: a miss without No Fail ends the play as a pass (stable's DoPass)
            else if session.target_ended().is_some() { to_rank = !cinema; ctx.fade_out(true) }
            else if paused_at.is_none() && music_time(&engine) >= quit_at as f64 || esc && (done || auto.is_some() || loaded_at.is_none()) { ctx.fade_out(true) }
            // and the storyboard ended (its last command time − 500)
            // (Cinema goes back to song select)
            else if done && fail.is_none() && t >= session.t_end - 500 + 3000 && t >= sb.end - 500 { to_rank = !cinema; ctx.fade_out(true) }
            else if (esc || boss) && !no_pause_wait && last_pause.is_some_and(|p| (t as f64) - p < 1000.0) {
                // a bottom-right notification (dark red, 100 ms per character)
                let s = ctx.opts.borrow().l("Player_WaitBeforePausing");
                ctx.notes.borrow_mut().show_default(&s, now, h as f32);
            } else if (esc || boss) && started {
                // the music channel pauses (already paused during Easy's recovery), `pause-loop` starts
                paused_at = Some(music_time(&engine).max(floor));
                last_pause = paused_at;
                engine.pause(true);
                pause_loop = Some((0.0, now));
                pause.pause(now, (mx, my), (w, h));
                prev_buttons = win.mouse_buttons();
            }
        } else if pause.active() {
            // DisableMouseButtons only applies while playing (stable's active-play window): not on the pause menu, but again while
            // waiting for the resume click (stable has cleared Paused then), so only the game keys click the resume cursor
            let disabled = ctx.playing.get() && ctx.opts.borrow().cfg.bool("MouseDisableButtons", false);
            let buttons = if taken.mouse || disabled { 0 } else { win.mouse_buttons() };
            // the game keys don't click the pause menu under a visible chat (they still click the resume cursor)
            let game_keys = !(pause.menu() && ctx.chat.borrow().visible());
            let click = buttons & !prev_buttons != 0 || game_keys && (win.is_xna_pressed(left) || win.is_xna_pressed(right));
            prev_buttons = buttons;
            let mut keys = vec![];
            for (k, c) in [(Key::ArrowUp, 'u'), (Key::ArrowDown, 'd'), (Key::Enter, '\n'), (Key::NumpadEnter, '\n'), (Key::Space, '\n'), (Key::Escape, '\x1b')] { if win.is_key_pressed(k) { keys.push(c) } }
            // the comment box's typing
            if typing { keys.clear() }
            if taken.keys { keys.retain(|c| !"ud".contains(*c)) }
            // the chat (or the options panel) has the keyboard
            if ctx.opts_took.get() { keys.clear() }
            // the pause menu takes no input under the open drawer
            let instant = no_pause_wait || mods & (128 | 8192) != 0 || mania || catch || taiko;
            let (sounds, act) = pause.update(now, (mx, my), click, &keys, (w, h), !ctx.fading_out() && !drawer_open, instant);
            for s in sounds { play_ui(s) }
            use osm_render::pause::Action;
            match act {
                Action::Continue => { pause_loop = None; sfx.loops(vec![]) }
                Action::Pause => pause_loop = Some((0.0, now)),
                // the music stays paused while Easy's recovery is still refilling
                Action::Resume => if let Some(p) = paused_at.take() { if recovery.0.is_none() { engine.pause(false) } floor = p }
                Action::Retry => { retry = true; ctx.fade_out(true) }
                Action::Back => ctx.fade_out(true),
                Action::None => {}
            }
            if pause.resume_hovered(now) { ctx.tip.borrow_mut().set(Some(&ctx.opts.borrow().l("Player_ClickToResume")), now) }
            // F1 on the fail menu (not when watching): the failed play again as a replay, at once
            if pause.failed_menu() && !(replaying || generated) && !taken.keys && win.is_key_pressed(Key::F1) { watch_failed = true; break }
            // F2 (offered by the fail menu's text): the failed play's replay to Replays/
            if pause.failed_menu() && !(replaying || generated) && !taken.keys && win.is_key_pressed(Key::F2) {
                let j = session.snapshot(&bm, false);
                let mut s = osm_render::ranking::Score::from_judged(&j, if mania { 0 } else { osm_render::ranking::max_combo(&bm, &j, mods) }, mods);
                s.player = ctx.opts.borrow().cfg.str("Username").filter(|u| !u.trim().is_empty()).unwrap_or("Guest").to_string();
                let md5 = std::fs::read(map_path).map(|b| osm_render::bancho::md5_hex(&b)).unwrap_or_default();
                let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
                let title = osm_render::replay_overlay::display_title(m("Artist"), m("Title"), m("Version"), &map_path.file_name().unwrap_or_default().to_string_lossy());
                ctx.export_replay(&local_play(&s, &md5, &j, true, &rec, skip_boundary), &title, h as f32);
            }
            track_cursor(&mut hist, Input { t: now as i32, x: mx, y: my, keys: buttons | (win.is_xna_down(left) as i32 * 5) | (win.is_xna_down(right) as i32 * 10) });
        }
        // quick retry (also while paused / failed): holding QuickRetry (or Ctrl+R) raises the transition overlay
        // +10 per 60 fps frame, releasing lowers it −3; at 100: `pause-retry-click` and the map restarts. Not with Cinema, nor
        // while a screen transition runs (== 2)
        let (v, st, ft) = ctx.fade.get();
        if mods & osm_render::modselect::CINEMA == 0 && st == Fade::Idle {
            let f = if retry_last.is_nan() { 0.0 } else { (now - retry_last).clamp(0.0, 100.0) / (1000.0 / 60.0) };
            let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
            // (a visible chat has the keyboard: the key reads as released)
            if !ctx.chat.borrow().visible() && (win.is_xna_down(ctx.opts.borrow().binds.key(QUICK_RETRY)) || ctrl && win.is_key_down(Key::KeyR)) {
                let v = (v.max(0.0) + 10.0 * f).min(100.0);
                if v >= 100.0 { play_ui(&["pause-retry-click"]); retry = true; ctx.fade.set((100.0, Fade::Done, ft)) } else { ctx.fade.set((v, st, ft)) }
            } else if v > 0.0 { ctx.fade.set(((v - 3.0 * f).max(0.0), st, ft)) }
        }
        retry_last = now;
        if let Some((v, last)) = pause_loop.as_mut() {
            let f = ((now - *last) / (1000.0 / 60.0)) as f32;
            let nv = (*v + (if win.focused() { 0.05 } else { -0.05 }) * f).clamp(0.0, 1.0);
            // (before the paused frames' early `continue`) (re)sent only on a change: the first update of a pause starts the loop
            if nv != *v || f == 0.0 { if let Some(s) = bank.map_file("pause-loop").or_else(|| ctx.bank.named("pause-loop")) { sfx.loops(vec![osm_audio::LoopSpec { key: (usize::MAX, 0), s, vol: nv, rate: 1.0, pan: 0.0 }]) } }
            (*v, *last) = (nv, now);
        }
        if paused_at.is_some() {
            ctx.player_bloom.set(false);
            if let Some(s) = skip.as_mut() { s.pause_dim(t, pause.bg_alpha(now), now) }
            if let Some(mut cv) = rx.try_iter().reduce(|mut a, mut b| { b.upload.append(&mut a.upload); b }) {
                // the playfield's cursor stays where it was; the live one goes over the pause screen
                if let Some(c) = cv.cursor.take() { cv.cmds.truncate(c) }
            if let Some(e) = &epilepsy { e.draw(&mut cv, now, true) }
                sparkles.draw(&mut cv, &play_sprites, now, 1.0 - pause.bg_alpha(now));
                let from = cv.cmds.len();
                pause.draw(&mut cv, now);
                if let Some(v) = visual.as_ref() { osm_render::draw::fade_from(&mut cv, from, v.pause_alpha(now)) }
                // the skip button is in stable's top layer: over the pause screen, under Visual Settings (Cinema: its layer is at alpha 0)
                if let Some(s) = skip.as_ref().filter(|_| !cinema) { s.draw(&mut cv, now) }
                if let Some(v) = visual.as_mut() { v.draw(&mut cv, now) }
                if cinema { cv.cursor = Some(cv.cmds.len()) } else { osm_render::skinned::draw_cursor_inputs(&mut cv, &play_sprites, &hist, now as i32, h as f32 / 480.0, |x, y| (x, y)) }
                ctx.present(win, cv);
            }
            let mut sl = slot.lock().unwrap();
            gclock.step(t, now, mods);
            // Easy's refill stands still while paused (its running knob pulse plays out on the game clock)
            if let Some(r) = recovery.0.as_mut() { r.1 = now }
            { let (sliding, spinning) = if fail.is_some() { (false, false) } else { objects.active(t) }; sparkles.tick(now, sliding, spinning, replaying || generated) }
            if sl.is_none() && ctx.frame_due(win, now) {
                let mut j = session.snapshot_after(&bm, true, frames_sent);
                frames_sent = session.input_count();
                if let Some((d, ..)) = recovery.0 { j.hold_display(t, d) }
                *sl = Some((j, t, fail_ticks, false, layers, (gclock.clone(), now), flashlight, knob(&recovery.0, now), None));
                renderer.kick()
            }
            drop(sl);
            renderer.flush();
            layers_t = now; // paused: the fades hold
            ctx.poll_sleep(win);
            continue;
        }
        if ctx.fading_out() { let _ = frozen.compare_exchange(i32::MIN, t, Relaxed, Relaxed); }
        // (taiko: once its judge has completed the play: under half a bar there fails it instead)
        if !passed && fail.is_none() && recovery.0.is_none() && t > session.t_end - 300 && (!taiko || session.completed()) {
            (passed, passed_at) = (true, now);
            // stable's `Ruleset.OnCompletion`: the additive layer (kiai / burst stars, cursor sparks) fades out over 700 ms
            completed.store(t, Relaxed);
            sparkles.completed = Some(now);
        }
        // outro skip: once passed (200 ms after the last object's end) with more than 3 s of storyboard left, the button comes back (only
        // the Skip key without an intro skip button, whose sprite never got a layer)
        if fail.is_none() && !outro_skip.0 && t > session.t_end - 300 && sb.end - t > 3000 {
            outro_skip.0 = true;
            if let Some(s) = skip.as_mut() { s.reopen(now) }
        }
        let skip_key = !taken.keys && win.is_xna_pressed(ctx.opts.borrow().binds.key(SKIP));
        // ToggleScoreboard flips the leaderboard (once loaded, no transition running; not with Alt, and Shift + it is the interface toggle)
        let (alt, shift) = (win.is_key_down(Key::AltLeft) || win.is_key_down(Key::AltRight), win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight));
        let toggle = !taken.keys && !alt && !shift && loaded_at.is_some() && ctx.fade.get().1 == Fade::Idle && win.is_xna_pressed(ctx.opts.borrow().binds.key(TOGGLE_SCOREBOARD));
        // Shift + it: the interface on / off (saved), "Interface enabled / disabled" for 1000 ms
        if !taken.keys && !alt && shift && loaded_at.is_some() && ctx.fade.get().1 == Fade::Idle && win.is_xna_pressed(ctx.opts.borrow().binds.key(TOGGLE_SCOREBOARD)) {
            let mut o = ctx.opts.borrow_mut();
            let on = !o.cfg.bool(iface_key, iface_default);
            o.cfg.set(iface_key, if on { "1" } else { "0" }.into());
            let s = o.l(if on { "Player_InterfaceEnabled" } else { "Player_InterfaceDisabled" });
            drop(o);
            ctx.notice.borrow_mut().show(&s, 1000.0, now, h as f32);
        }
        if let Some(b) = board.as_mut() {
            if toggle {
                let (shown, hidden) = { let o = ctx.opts.borrow(); (o.l("Player_ScoreBoardShowStatus2"), o.l("Player_ScoreBoardShowStatus")) };
                b.toggle(break_mode, shown, hidden, now);
                if !(replaying || generated) { ctx.opts.borrow_mut().cfg.set("ScoreboardVisible", if b.always_visible { "1" } else { "0" }.into()) }
            }
            let ev = session.events();
            for e in &ev[combo_seen.min(ev.len())..] { max_combo = max_combo.max(e.combo) }
            combo_seen = ev.len();
            // a lazer skin layout's leaderboard box sets the board's rows and width
            b.fit_layout(play_sprites.layout.as_ref(), ["osu", "taiko", "fruits", "mania"][mode_n.clamp(0, 3) as usize], now, h as f32);
            b.update(now, ev.last().map_or(0, |e| e.score), max_combo, break_mode, done, h as f32);
        }
        // mania scroll speed: IncreaseSpeed / DecreaseSpeed (or Ctrl + Plus / Minus), until 5 s past the first note (any time when watching)
        if mania && !taken.keys && (t <= first_note + 5000 || replaying || generated) {
            let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
            let (inc, dec) = { let b = &ctx.opts.borrow().binds; (b.key(MANIA_FASTER), b.key(MANIA_SLOWER)) };
            let d = if win.is_xna_pressed(inc) || ctrl && win.is_xna_pressed("OemPlus") { 1 } else if win.is_xna_pressed(dec) || ctrl && win.is_xna_pressed("OemMinus") { -1 } else { 0 };
            if d != 0 {
                // the player's change owns the speed: a watched replay's speeds no longer apply
                speed_owned = true;
                speed = (speed + d).clamp(1, 40);
                relative_speed.store(osm_beatmap::mania::relative_speed(&bm, mods, speed, bpm_scale).to_bits(), Relaxed);
                if !(replaying || generated) {
                    ctx.opts.borrow_mut().cfg.set("ManiaSpeed", speed.to_string());
                    if per_map { if let Some(d) = ctx.sets.borrow_mut().iter_mut().flatten().find(|d| d.path == map_path) { d.mania_speed = speed as u8 } }
                }
                let msg = ctx.opts.borrow().l("ConfigMania_OsuManiaSpeedSet").replace("{0}", &mania_speed_text(ctx, speed));
                ctx.notice.borrow_mut().show(&msg, 1750.0, now, h as f32);
            }
        }
        // a watched mania replay's scroll speed (its frames' y): a relative speed, or the speed setting for replays from 20141029 to
        // 20151010; not once the player changed the speed (stable's `SpeedMania.SetSpeed`, not owned)
        if let (Some(ver), Some(frames), false) = (replay_speed, auto.as_ref(), speed_owned) {
            if let Some(f) = frames.partition_point(|i| i.t <= t).checked_sub(1).map(|k| frames[k]).filter(|f| f.y > 0.0) {
                let bpm_k = osm_beatmap::mania::relative_speed(&bm, mods, 1, bpm_scale);
                let rel = if (20141029..20151010).contains(&ver) { speed = (f.y as f64).round().clamp(1.0, 40.0) as i32; speed as f64 * bpm_k } else {
                    speed = (f.y as f64 / bpm_k).round().clamp(1.0, 40.0) as i32;
                    f.y as f64
                };
                relative_speed.store(rel.to_bits(), Relaxed);
            }
        }
        let outro_now = outro_skip.0 && !outro_skip.1;
        let skipped = match skip.as_mut().filter(|_| fail.is_none() && !ctx.fading_out() && started) {
            Some(s) => {
                // no skip-button clicks under the open drawer
                let buttons = if taken.mouse || drawer_open { 0 } else { win.mouse_buttons() };
                let click = buttons & !prev_buttons != 0 || win.is_xna_pressed(left) || win.is_xna_pressed(right);
                prev_buttons = buttons;
                // still before the audio start (lead-ins under 10 s) with a skip point past 6 s: the first skip only goes to 0, the button stays
                let double = !outro_now && t < if song_start > -10000.0 { 0 } else { -(song_start as i32) } - if replaying || generated { 50 } else { 0 } && s.target > 6000;
                s.update(now, t, (mx, my), click, skip_key, (w, h), rng().next_range(0, 300) as f64, double).then_some(double)
            }
            None => (outro_now && skip_key && fail.is_none() && !ctx.fading_out()).then_some(false),
        };
        if let Some(double) = skipped {
            play_ui(&["menuhit"]);
            if outro_now {
                // to the results at once
                outro_skip.1 = true;
                to_rank = !cinema;
                ctx.fade_out(true);
            } else {
                // the screen flashes 80 % dark, the epilepsy warning and queued sample events (the countdown) stop, seek to the
                // skip point + rand(−80, 90) (or 0)
                ctx.flash(80.0);
                countdown_sounds.clear();
                if let Some(e) = epilepsy.as_mut() { e.skip(now) }
                let to = if double { 0.0 } else { (skip.as_ref().map_or(0, |s| s.target) + rng().next_range(-80, 90)) as f64 };
                engine = start_music(music.clone(), to);
                floor = to;
                session.skip(t, to as i32);
            }
        }
        // (catch's playfield isn't raised 16 like osu!'s)
        let (x, y) = Scene::screen_to_field(mx, my, w, h);
        let y = if catch { y - 16.0 } else { y };
        mouse_lamps.store(replaying || generated || !ctx.opts.borrow().cfg.bool("MouseDisableButtons", false), Relaxed);
        // DisableMouseButtons masks the mouse only while playing (stable's active-play window): in the lead-in, breaks and outro mouse
        // presses still count (and expand the cursor)
        let keys = if mania {
            // mania: one bit per column, held when its key (or a special column's alternate) is down
            column_keys.iter().enumerate().fold(0, |b, (c, ks)| b | (ks.iter().any(|k| win.is_xna_down(k)) as i32) << c)
        } else {
            let k = (if ctx.playing.get() && ctx.opts.borrow().cfg.bool("MouseDisableButtons", false) { 0 } else { win.mouse_buttons() }) | ((win.is_xna_down(left) as i32) * 5) | ((win.is_xna_down(right) as i32) * 10) | ((win.is_xna_down(smoke) as i32) * 16); // replay frame bit 16 = Smoke
            if catch {
                // catch: the dash key counts as M1 (like stable's left button); the move keys ride on bits a replay frame never has
                let b = &ctx.opts.borrow().binds;
                k | (win.is_xna_down(b.key(FRUITS_DASH)) as i32) | (win.is_xna_down(b.key(FRUITS_LEFT)) as i32 * osm_beatmap::judge::CATCH_LEFT) | (win.is_xna_down(b.key(FRUITS_RIGHT)) as i32 * osm_beatmap::judge::CATCH_RIGHT)
            } else if taiko {
                // taiko: the left mouse button and the centre keys hit the centre (left / right half), the right button and the rim keys
                // the rim; the bits are stable's replay buttons (Left1 / Left2 centre, Right1 / Right2 rim)
                use osm_beatmap::taiko::judge::{DON_L, DON_R, KAT_L, KAT_R, PRESS_SHIFT};
                let b = &ctx.opts.borrow().binds;
                let mouse = if ctx.playing.get() && ctx.opts.borrow().cfg.bool("MouseDisableButtons", false) { 0 } else { win.mouse_buttons() & 3 };
                let bits = [DON_L, DON_R, KAT_L, KAT_R];
                let down = [TAIKO_INNER_LEFT, TAIKO_INNER_RIGHT, TAIKO_OUTER_LEFT, TAIKO_OUTER_RIGHT].map(|k| win.is_xna_down(b.key(k)));
                let held = mouse | down.iter().zip(bits).fold(0, |a, (&d, bit)| a | d as i32 * bit) | (win.is_xna_down(smoke) as i32 * 16);
                // stable's instant presses: a key down that wasn't at the last update, a mouse button down while its side (the button, or a
                // key press on that side) wasn't
                let mut new = (0..4).filter(|&k| down[k] && !taiko_prev.0[k]).fold(0, |a, k| a | bits[k]);
                if mouse & 1 != 0 && taiko_prev.1 & 1 == 0 { new |= DON_L }
                if mouse & 2 != 0 && taiko_prev.1 & 2 == 0 { new |= KAT_L }
                taiko_prev = (down, (mouse & 1 != 0 || new & 5 != 0) as i32 | ((mouse & 2 != 0 || new & 10 != 0) as i32) << 1);
                held | new << PRESS_SHIFT
            } else { k }
        };
        // input is recorded from the song's start (the cursor is drawn from it), judging only from `t_start`
        // an input frame whenever the mouse / keys changed, plus a heartbeat so the cursor lerp never runs far ahead of a stale frame.
        // Not before the start: song time stands still there, so the frames would pile up at one time and pop out as one trail when the clock moves.
        // Instead the first frame carries the pre-start trail over (wall-time `hist`, back-dated from now in song time; keys dropped, so no presses)
        if started && last_in.3 == i32::MIN && auto.is_none() {
            for i in &hist {
                let (hx, hy) = Scene::screen_to_field(i.x, i.y, w, h);
                let hy = if catch { hy - 16.0 } else { hy };
                let it = t + osm_beatmap::score::to_rate((i.t as f64 - now).min(0.0), mods) as i32;
                session.push(Input { t: it, x: hx, y: hy, keys: 0 });
                last_in = (hx, hy, 0, it);
            }
        }
        // still recorded after a fail or the end (judging stopped there) so the key overlay follows the keys like stable's, which polls the live input
        if started && auto.is_none() && ((x, y, keys) != (last_in.0, last_in.1, last_in.2) || t - last_in.3 >= 8) {
            session.push(Input { t: t.max(last_in.3), x, y, keys });
            last_in = (x, y, keys, t.max(last_in.3));
        }
        if started && paused_at.is_none() {
            while let Some(&(at, name, fallback)) = countdown_sounds.first().filter(|c| c.0 <= t) {
                countdown_sounds.remove(0);
                let name = if countdown_fallback { fallback.unwrap_or(name) } else { name };
                // stable's song-time sample queue (countdown, section pass / fail, storyboard samples) pauses with the game: the music engine's stream
                if let Some(s) = bank.map_file(name).or_else(|| ctx.bank.named(name)).filter(|_| t - at < 400) { engine.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
            }
        }
        if let Some((from, last)) = target_count.as_mut().filter(|_| started && paused_at.is_none()) {
            let beat = osm_render::countdown::sync_beat(&bm.timing_points, t);
            if beat != *last && t > *from { if let Some(s) = bank.named("count") { engine.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) } }
            *last = beat;
        }
        if let Some(nc) = nightcore.as_mut().filter(|_| started) {
            engine.hits(nc.update(&bm, t).iter().filter_map(|n| bank.named(n)).map(|s| osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }).collect());
        }
        let sixty = sixty_clock.tick(now);
        // (catch: the catcher moves from the song's start, not only once the first object approaches, like stable's ruleset input)
        // (taiko: presses sound the drum from the song's start too, like stable's game-press handler)
        if !done && (t >= session.t_start || ((catch || taiko) && started)) {
            session.sixty_now = Some(sixty);
            // (catch moves the catcher by the update's real time; stable's catcher doesn't move while paused)
            session.elapsed_now = Some(now - catch_last.unwrap_or(now));
            catch_last = Some(now);
            if !(catch && paused_at.is_some()) { session.advance_to(t + 1) }
            if let Some(play) = session.mania_play() {
                // mania plays a note's sound when its key is pressed (or the column's next note's on an empty press)
                let rate = osm_audio::samples_rate(&bm, mods);
                let cols = play.columns.max(1) as f32;
                let hits: Vec<osm_audio::Hit> = play.sounds[mania_sounds.min(play.sounds.len())..].iter().flat_map(|&(_, i, which)| {
                    let n = &play.notes[i];
                    osm_audio::mania_hits(&bm, &bank, n, which == osm_beatmap::mania::judge::Sound::Head, ((n.column as f32 + 1.0) / cols - 0.5) * 0.8, rate)
                }).collect();
                mania_sounds = play.sounds.len();
                engine.hits(hits);
            } else if catch {
                // catch: a catch plays its object's sound (and a banana ending a combo its own); misses are silent
                if session.catch_count() > catch_sounds {
                    let (objs, rate) = (session.catch_objects(), osm_audio::samples_rate(&bm, mods));
                    let hits: Vec<osm_audio::Hit> = session.catches()[catch_sounds..].iter().flat_map(|c| osm_audio::catch_hits(&bm, &bank, &objs[c.obj], c.caught, c.throw, rate)).collect();
                    catch_sounds = session.catch_count();
                    engine.hits(hits);
                }
            } else if taiko {
                // taiko: every press plays its drum sounds (from its key's side), a big note's hit its finish / whistle, a cleared swell
                // `spinner-osu`
                let rate = osm_audio::samples_rate(&bm, mods);
                let mut hits: Vec<osm_audio::Hit> = session.taiko_drums()[taiko_drums..].iter().flat_map(|d| osm_audio::taiko_drum(&bm, &bank, d.t, d.keys, taiko_native, rate)).collect();
                taiko_drums = session.taiko_drums().len();
                let (objs, ev) = (session.taiko_objects(), session.events());
                hits.extend(ev[taiko_results.min(ev.len())..].iter().filter(|e| e.part == osm_beatmap::judge::Part::Circle).flat_map(|e| osm_audio::taiko_result(&bm, &bank, &objs[e.obj], e.code, taiko_native, rate)));
                taiko_results = ev.len();
                engine.hits(hits);
            } else { engine.hits(sched.poll(&bm, &bank, session.events())) }
            // shortcut: hit sounds share the music engine, so a pause also holds a hit sound mid-play (stable's direct samples play out) and a
            // fail doesn't cut the queued samples (stable stops them); upgrade with a per-sound pause / stop in the engine
            // Easy spent a life: the music pauses, `readys`, and the bar refills 0.08 HP per game ms until 5 short of the HP, then `gos`
            if session.recoveries() > recovery.1 {
                recovery = (Some((session.snapshot(&bm, true).hp_display_at(t) as f32, now, now)), session.recoveries());
                engine.pause(true);
                if let Some(s) = bank.map_file("readys").or_else(|| ctx.bank.named("readys")) { sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
            }
            // a replay (or Auto) reached its last frame: stable's replay-to-end flag, kept for the session
            if auto.as_ref().and_then(|a| a.last()).is_some_and(|l| l.t <= t) { ctx.replay_to_end.set(true) }
            // combo-burst sound (Player, skins without CustomComboBurstSounds): `comboburst-N` cycling from 0, else `comboburst`. With the list,
            // every combo-raising hit whose new combo the list's binary search finds plays `comboburst-<index>` instead (ruleset).
            if session.events().len() != burst.0 {
                let ev = session.events();
                for k in burst.0..ev.len() {
                    let (prev, combo) = (if k == 0 { 0 } else { ev[k - 1].combo }, ev[k].combo);
                    if combo <= prev || combo == custom_burst.1 { continue }
                    custom_burst.1 = combo;
                    if let Some(i) = net_binary_search(&custom_burst.0, combo) {
                        if let Some(s) = bank.map_file(&format!("comboburst-{i}")).or_else(|| ctx.bank.named(&format!("comboburst-{i}"))) { sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
                    }
                }
                // combo break: a result that breaks a combo above 20 plays `combobreak` (volume 100), not with Relax / Autopilot.
                // (each break plays its own; stable's red flash with it is the tournament client's player-name text only, = -spectateclient)
                let ev = session.events();
                let breaks = ev[burst.0.saturating_sub(1)..].windows(2).filter(|w| w[0].combo > 20 && w[1].combo == 0).count();
                if let Some(s) = bank.map_file("combobreak").or_else(|| ctx.bank.named("combobreak")).filter(|_| mods & (128 | 8192) == 0) {
                    sfx.hits((0..breaks).map(|_| osm_audio::Hit { rate: 1.0, t: 0.0, s: s.clone(), vol: 1.0, pan: 0.0 }).collect())
                }
                burst.0 = ev.len();
                let rate = osm_beatmap::score::to_rate(1.0, mods);
                let n = if mods & osm_render::modselect::CINEMA != 0 { 0 } else if mania { osm_beatmap::judge::combo_bursts_mania(osm_beatmap::judge::update_combos(session.events()), rate).len() }
                    else { osm_beatmap::judge::combo_bursts(osm_beatmap::judge::update_combos(session.events()), &spinner_spans, rate).len() };
                for _ in burst.1..n {
                    if !custom_burst.0.is_empty() { continue }
                    let s = bank.map_file(&format!("comboburst-{}", burst.2)).or_else(|| ctx.bank.named(&format!("comboburst-{}", burst.2))).inspect(|_| burst.2 += 1)
                        .or_else(|| if burst.2 > 0 { burst.2 = 1; bank.map_file("comboburst-0").or_else(|| ctx.bank.named("comboburst-0")) } else { bank.map_file("comboburst").or_else(|| ctx.bank.named("comboburst")) });
                    if let Some(s) = s { sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
                }
                burst.1 = n;
            }
            // section pass / fail: judged as a break starts (past the first object, not failed), the sample at
            // `section_time` + 20 (pass) / + 130 (fail); the visual is `Scene::sections`
            while let Some(&(s, e)) = bm.breaks.get(section.0).filter(|b| t >= b.0 && bm.metadata.get("Title").map(String::as_str) != Some("osu! tutorial")) {
                section.0 += 1;
                if s <= first || session.failed().is_some() { continue }
                let pass = session.snapshot(&bm, true).hp_at(s) >= if mania { 160.0 } else { 100.0 };
                passing = pass;
                // the pass / fail blink and sound only where the ruleset has warning arrows (not mania)
                if let Some(at) = osm_render::skinned::section_time(s, e).filter(|_| !mania) { section.1 = Some((at + osm_render::skinned::section_sound(pass), pass)) }
            }
            // storyboard samples: each plays once, when the song time is at or up to 400 ms past it while the song advances (stable's
            // sample events); Fail-layer ones only while failing, Pass-layer ones while passing
            if t > sb_last {
                let due: Vec<usize> = (0..sb.samples.len()).filter(|&i| { let x = &sb.samples[i]; !sb_played[i] && x.time <= t && x.time > t - 400 && match x.layer {
                    osm_beatmap::storyboard::Layer::Fail => !passing, osm_beatmap::storyboard::Layer::Pass => passing, _ => true } }).collect();
                for &i in &due { sb_played[i] = true }
                engine.hits(due.iter().filter_map(|&i| { let x = &sb.samples[i]; Some(osm_audio::Hit { rate: osm_audio::samples_rate(&bm, mods), t: 0.0, s: sb_samples.get(&x.path)?.clone()?, vol: x.volume as f32 / 100.0, pan: 0.0 }) }).collect());
            }
            sb_last = t;
            if let Some((at, pass)) = section.1.filter(|d| t >= d.0) {
                section.1 = None;
                if let Some(s) = bank.map_file(if pass { "sectionpass" } else { "sectionfail" }).or_else(|| ctx.bank.named(if pass { "sectionpass" } else { "sectionfail" })).filter(|_| t < at + 500) { engine.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
            }
            if last_loops.elapsed() >= Duration::from_millis(8) {
                if let Some(play) = session.mania_play() {
                    // a held converted long note's slider loop: one at a time, until any long note is let go / judged
                    let slide = play.slides.last().filter(|&&(_, from)| !play.slide_stops.iter().any(|&s| s >= from));
                    engine.loops(slide.and_then(|&(i, from)| osm_audio::mania_slide(&bm, &bank, &play.notes[i], from)).into_iter().collect());
                } else {
                    let follow: Vec<_> = session.open_follow().into_iter().map(|(oi, from)| (oi, from, session.ball(oi, t).map_or(256.0, |p| p.0))).collect();
                    engine.loops(osm_audio::live_loops(&bm, &bank, &follow, session.last_spin(), t));
                }
                last_loops = Instant::now();
            }
            // Slider / spinner loops stop, `failsound` (on the sfx stream so the menu's music stop does not cut it)
            // Perfect: a fail restarts the map (the retry click and a normal screen change) instead of the fail animation
            if session.failed().is_some() && mods & osm_render::modselect::PF != 0 && !retry {
                play_ui(&["pause-retry-click"]);
                retry = true;
                engine.loops(vec![]);
                ctx.fade_out(true);
            } else if session.failed().is_some() && fail.is_none() && mods & osm_render::modselect::PF == 0 {
                let hz = music.as_ref().map_or(44100.0, |m| m.native_hz() as f64);
                let (tempo, freq) = music_speed();
                fail = Some(Fail { freq: hz, initial: hz, tempo, rate: tempo * freq, ticks: 0, last: now, song: music_time(&engine).max(floor), t0: now });
                if !mania && !catch && !(replaying || generated) { rec.fail(t, if taiko { taiko_frame_pos(keys) } else { (x, y) }) }
                engine.loops(vec![]);
                if let Some(s) = bank.map_named("failsound") { sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
            }
            if fail.is_some() || t > session.t_end { done = true }
        }
        if started && paused_at.is_none() && !(replaying || generated) {
            // (a catch frame is at the catcher's x; its y is stable's 9999)
            let pos = match (&mania_stage, session.catcher()) {
                (Some(st), _) => (scores::mania_key_value(keys, st.columns, st.special_right()) as f32, f64::from_bits(relative_speed.load(Relaxed)) as f32),
                (None, Some(c)) => (c.x, 9999.0),
                (None, None) if taiko => taiko_frame_pos(keys),
                (None, None) => (x, y),
            };
            // a catch frame also counts as important when the move / dash keys change (the ruleset's important frames)
            let catch_keys = keys & (osm_beatmap::judge::CATCH_LEFT | osm_beatmap::judge::CATCH_RIGHT | 5);
            if taiko { rec.instant(t, pos, keys & 31, keys >> osm_beatmap::taiko::judge::PRESS_SHIFT & 15) }
            let rec_important = rec.update(sixty, t, pos, if mania { 0 } else { keys & 31 }, session.events().last(), fail.is_some(), session.v2_portions());
            let moved = catch && std::mem::replace(&mut catch_important, catch_keys) != catch_keys;
            if moved && !rec_important && !sixty { rec.force(t, pos, keys & 31) }
            let important = rec_important || moved;
            // stable's play flags (osu!): a game click on a hittable object, the touch-device and aim-assist patterns
            if !mania && !catch && !taiko {
                let hovered = session.circle_at(t, (x, y));
                let click = keys & 15 & !flag_keys != 0;
                flag_keys = keys;
                if click && hovered.is_some() { flags.circle_clicked(now) }
                let spinning = bm.hit_objects.iter().any(|o| matches!(o.kind, osm_beatmap::Kind::Spinner { end_time } if o.time <= t && t <= end_time));
                flags.update(now, (x, y), hovered, important, break_mode, spinning);
            }
        }
        // once the play is over (failed or finished) the session takes no input, but the cursor still follows the mouse; same before the
        // start (Visual Settings open), where song time stands still and the playfield's trail would never fade
        // (mania's game cursor is always the live mouse: its input frames hold keys, not positions)
        if ((done || !started) || mania || catch || taiko) && paused_at.is_none() {
            track_cursor(&mut hist, Input { t: now as i32, x: mx, y: my, keys: if taken.mouse { 0 } else { win.mouse_buttons() } | (win.is_xna_down(left) as i32 * 5) | (win.is_xna_down(right) as i32 * 10) });
        }
        // mania hides the game cursor while playing (`RulesetMania.AllowMouseHide`; replays too), elsewhere after 1 s without moving; fade out 300 ms,
        // in 100 ms, each from the current alpha
        if mania || catch || taiko {
            // (catch and taiko: replays too, their rulesets' `AllowMouseHide`)
            let hide = (active_play || ctx.ripple_play.get().0 || ((catch || taiko) && (replaying || generated) && started)) && paused_at.is_none();
            if hide != mania_cursor.0 {
                let a = mania_cursor.2 + (if mania_cursor.0 { 0.0 } else { 1.0 } - mania_cursor.2) * ((now - mania_cursor.1) / if mania_cursor.0 { 300.0 } else { 100.0 }).clamp(0.0, 1.0) as f32;
                mania_cursor = (hide, now, a);
            }
        }
        if let Some(f) = fail.as_mut().filter(|_| paused_at.is_none()) {
            if f.advance(now, |r| engine.music_rate(r)) {
                // the fail menu: music paused, `pause-loop`
                paused_at = Some(f.song_at(now));
                engine.stop();
                pause_loop = Some((0.0, now));
                pause.fail(now, &ctx.opts.borrow().l("Player_PressToViewReplay"), ctx.builtin);
                prev_buttons = win.mouse_buttons();
            }
        }
        // cursor sparkles: Relax / Autopilot hits since the last frame burst in their combo colour
        {
            let relax = mods & (osm_render::modselect::RX | osm_render::modselect::AP) != 0;
            let events = session.events();
            let hits: Vec<_> = events[sparkle_seen.min(events.len())..].iter()
                .filter(|e| relax && e.code > 0 && matches!(e.part, osm_beatmap::judge::Part::Circle | osm_beatmap::judge::Part::Head))
                .map(|e| (objects.colour(e.obj, skin_on.load(Relaxed), &play_sprites), e.part == osm_beatmap::judge::Part::Circle)).collect();
            sparkle_seen = events.len();
            let k = if mania || catch || taiko { win.mouse_buttons() } else { replay_keys.unwrap_or(keys) };
            let (sliding, spinning) = if fail.is_some() { (false, false) } else { objects.active(t) };
            sparkles.update(&osm_render::sparkles::Frame { now, cursor, cursor_alpha: 1.0, ratio: h as f32 / 480.0,
                can_burst: started && loaded_at.is_some() && paused_at.is_none() && !pause.active() && fail.is_none() && !ctx.ripple_play.get().0 && !cinema,
                watching: replaying || generated, relax, kiai: osm_render::menu::kiai(&bm, t as f64), in_break: break_mode, buttons: (k & 1 != 0, k & 2 != 0),
                sliding, spinning, hits: &hits, my_pc_sucks: ctx.opts.borrow().cfg.bool("MyPcSucks", false) });
        }
        // a new frame as soon as the render thread took the last one (uncapped like stable's "Unlimited" limiter; a snapshot + draw list is ~0.2 ms).
        // Also after the end: the screen fade only advances in `present`, so stopping here froze the fade-out to the ranking screen.
        // Player layer fades, real time from the load (Player skips its update until then): the scorebar toward the interface toggle,
        // the playfield toward `playfield_target`; once passed the HUD (score, combo, HP bar) takes the playfield's alpha (× the toggle), so it
        // fades out with it. Held after a fail (the fail animation drives the playfield, `fail_fx`) and while paused.
        if loaded_at.is_some() && fail.is_none() {
            let dt = now - layers_t;
            let field = osm_render::skinned::step_layer(layers.0, osm_render::skinned::playfield_target(t, first, passed), dt);
            let iface = ctx.opts.borrow().cfg.bool(iface_key, iface_default);
            interface_on.store(iface, Relaxed);
            let iface = if iface { 1.0 } else { 0.0 };
            layers = (field, if passed { field * iface } else { osm_render::skinned::step_layer(layers.1, iface, dt) }, 1.0 - ((now - passed_at) / 100.0).clamp(0.0, 1.0) as f32);
        }
        layers_t = now;
        {
            let mut sl = slot.lock().unwrap();
            if started { gclock.step(t, now, mods) }
            if let Some((d, last, pulse)) = recovery.0 {
                let d = (d as f64 + 0.08 * (now - last)).min(200.0) as f32;
                // a new knob pulse once the last one has finished
                recovery.0 = Some((d, now, if now - pulse >= 150.0 { now } else { pulse }));
                if d as f64 > session.hp() - 5.0 {
                    recovery.0 = None;
                    if let Some(s) = bank.map_file("gos").or_else(|| ctx.bank.named("gos")) { sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
                    engine.pause(false);
                }
            }
            // the Player's bloom update runs once it has loaded and not while the screen fades out; a screen fade's pass set earlier in
            // the same update is then the Player's to keep or cancel
            let (fv, fst, _) = ctx.fade.get();
            ctx.player_bloom.set(bloom && loaded_at.is_some() && !matches!(fst, Fade::Out | Fade::Done));
            let fade = (ctx.player_bloom.get() && (fst != Fade::Idle || fv > 0.0)).then(|| ((fv.clamp(0.0, 100.0) / 100.0) as f32, fst == Fade::Idle));
            if sl.is_none() && ctx.frame_due(win, now) {
                let mut j = session.snapshot_after(&bm, true, frames_sent);
                frames_sent = session.input_count();
                if let Some((d, ..)) = recovery.0 { j.hold_display(t, d) }
                *sl = Some((j, t, fail_ticks, bloom, layers, (gclock.clone(), now), flashlight, knob(&recovery.0, now), fade));
                renderer.kick();
                posted_at = Some(now);
            }
        }
        // a snapshot just went out: wait for its draw list (up to a poll interval, which this wait replaces) and present it now, not
        // on the next poll
        renderer.flush();
        let wait_for = posted_at.take();
        let waited = wait_for.and_then(|at| rx.recv_timeout(Duration::from_millis(1)).ok().map(|cv| (cv, at)));
        let drawn_for = waited.as_ref().map(|w| w.1);
        if let Some(mut cv) = waited.map(|w| w.0).into_iter().chain(rx.try_iter()).reduce(|mut a, mut b| { b.upload.append(&mut a.upload); b }) {
            // the retry counter (the interface layer), under the cursor
            if let Some(t) = retry_text.as_mut() {
                let mut layer = osm_render::draw::Canvas::new(cv.w, cv.h, 0);
                t.draw(&mut layer, now);
                let at = cv.cursor.unwrap_or(cv.cmds.len()).min(cv.cmds.len());
                if let Some(c) = cv.cursor.as_mut() { *c += layer.cmds.len() }
                cv.cmds.splice(at..at, layer.cmds);
            }
            // the leaderboard, between the ruleset and the HUD
            // where the replay overlay goes: after the scoreboard, under the HUD
            let mut overlay_at = cv.hud.filter(|&i| i <= cv.cmds.len());
            if let (Some(b), Some(at)) = (board.as_ref(), overlay_at) {
                let mut layer = osm_render::draw::Canvas::new(cv.w, cv.h, 0);
                b.draw_laid_out(&mut layer, &play_sprites, now, ["osu", "taiko", "fruits", "mania"][mode_n.clamp(0, 3) as usize], if mania { 135.0 } else if catch { 100.0 } else if taiko { 264.0 } else { 205.0 });
                if let Some(c) = cv.cursor.as_mut().filter(|c| **c >= at) { *c += layer.cmds.len() }
                overlay_at = Some(at + layer.cmds.len());
                cv.cmds.splice(at..at, layer.cmds);
            }
            // after the fail / the end the playfield stops taking input, but stable's cursor still follows the mouse: swap in the live one (keeping the bloom pass).
            // Not when watching / Auto: replay mode drives the cursor from the frames the whole time (Auto's start at (256, 500) from −100000)
            if let (Some(c), true) = (cv.cursor, (done || !started) && auto.is_none()) {
                let tail = cv.cmds.split_off(c);
                osm_render::skinned::draw_cursor_inputs(&mut cv, &play_sprites, &hist, now as i32, h as f32 / 480.0, |x, y| (x, y));
                cv.cmds.extend(tail.into_iter().filter(|c| matches!(c, osm_render::draw::Cmd::Bloom { .. })));
            }
            if mania || catch || taiko {
                let (hidden, since, from) = mania_cursor;
                let a = from + (if hidden { 0.0 } else { 1.0 } - from) * ((now - since) / if hidden { 300.0 } else { 100.0 }).clamp(0.0, 1.0) as f32;
                // the bloom pass stays last
                let bloom: Vec<_> = cv.cmds.iter().position(|c| matches!(c, osm_render::draw::Cmd::Bloom { .. })).map(|i| cv.cmds.split_off(i)).unwrap_or_default();
                // the trail spawns only while it shows: not from the movement while it was hidden (from the show, when it came back from 0)
                // and stops once it has faded out (pieces already laid keep fading)
                let trail = if hidden { f64::NEG_INFINITY..since + 300.0 * (from as f64 - 0.001).max(0.0) }
                    else if from <= 0.001 { since..f64::INFINITY } else { f64::NEG_INFINITY..f64::INFINITY };
                osm_render::skinned::draw_cursor_fading(&mut cv, &play_sprites, &hist, now as i32, h as f32 / 480.0, |x, y| (x, y), a, trail);
                cv.cmds.extend(bloom);
            }
            // the Player's own layers (sparkles, skip, warning, loading spinner, Visual Settings) go under the cursor: stable draws the
            // cursor after the whole Player
            let cursor = cv.cursor.map(|c| cv.cmds.split_off(c.min(cv.cmds.len())));
            sparkles.draw(&mut cv, &play_sprites, now, 1.0);
            if loaded_at.is_some() { replay_overlay.draw(&mut cv, now, t, layers.1, cinema, overlay_at) }
            if let Some(s) = skip.as_ref().filter(|_| !cinema) { s.draw(&mut cv, now) } // Cinema: its layer is at alpha 0
            if let Some(e) = &epilepsy { e.draw(&mut cv, now, loaded_at.is_some()) }
            if loaded_at.is_none() { load_spinner.draw(&mut cv, now) }
            if let Some(v) = visual.as_mut() { v.draw(&mut cv, now) }
            if let Some(c) = cursor { cv.cursor = Some(cv.cmds.len()); cv.cmds.extend(c) }
            // song select's outro goes between the background and the playfield (stable draws the old screen before the new one)
            if let Some((o, o_t0)) = outro.as_mut() {
                let now = o_t0.elapsed().as_secs_f64() * 1000.0;
                if o.outro_done(now) { outro = None } else {
                    let under = o.draw(now, (cv.w, cv.h), &ctx.sprites()).cmds;
                    if let Some(c) = cv.cursor.as_mut() { *c += under.len() }
                    let at = cv.under;
                    cv.cmds.splice(at..at, under);
                }
            }
            let submit = ctx.t0.elapsed().as_secs_f64() * 1000.0;
            ctx.present(win, cv);
            frames += 1;
            // latency: snapshot posted → submitted, and the GL submit + swap
            if let Some(at) = drawn_for { let done = ctx.t0.elapsed().as_secs_f64() * 1000.0; lat = (lat.0 + submit - at, lat.1 + done - submit, lat.2 + 1) }
        }
        if verbose && stat.elapsed() >= Duration::from_secs(2) {
            let n = lat.2.max(1) as f64;
            eprintln!("song {:>7} ms | {:.1} fps | {:.0} input polls/s | judged to {} | events {} | snapshot→submit {:.2} ms, submit+swap {:.2} ms", t, frames as f32 / stat.elapsed().as_secs_f32(), iters as f32 / stat.elapsed().as_secs_f32(), session.now(), session.events().len(), lat.0 / n, lat.1 / n);
            (frames, iters, stat, lat) = (0, 0, Instant::now(), (0.0, 0.0, 0));
        }
        // (the wait for the frame already slept this iteration)
        if wait_for.is_none() { ctx.poll_sleep(win) }
    }
    ctx.paused.set(false);
    ctx.player_bloom.set(false);
    // the play is over: the screen's brightness eases back for the ranking (not gameplay)
    osm_render::brightness::set_lift(1.0);
    // the play screen ends (stable's Player disposal): a play counts, and a retry adds to the retries in a row, any other exit ends them
    // (Auto and watched replays are replay mode: neither)
    if !(replaying || generated) {
        ctx.play_count.set(ctx.play_count.get() + 1);
        ctx.retry_count.set(if retry { ctx.retry_count.get() + 1 } else { 0 });
    }
    quit.store(true, Relaxed);
    if let Renderer::Thread(r) = renderer { let _ = r.join(); }
    let j = session.snapshot(&bm, false);
    if let Some(e) = j.events.last() {
        println!("{} score {} | combo {} | accuracy {:.2}% | 300:{} 100:{} 50:{} miss:{}", if fail.is_some() { "FAILED" } else { "finished" }, e.score, e.combo, j.accuracy_at(i32::MAX), e.n300, e.n100, e.n50, e.miss);
    }
    // stable submits the play as the Player closes (`HandleScoreSubmission`): a pass, a fail or a quit / retry
    ctx.submitting.set(false);
    // the play as a replay file, for the Export button when it's watched next
    let mut own_osr = None;
    if !(replaying || generated) {
        // stable's Pass: set on completion, so leaving after it (Esc, quick retry) still submits a pass
        let passed = (passed || to_rank) && fail.is_none() && session.failed().is_none();
        let failed_at = session.failed();
        let mut s = osm_render::ranking::Score::from_judged(&j, if mania { 0 } else { osm_render::ranking::max_combo(&bm, &j, mods) }, mods);
        if mania { s.mods = osm_beatmap::mania::canonical_key_mods(&bm, mods) }
        s.player = ctx.opts.borrow().cfg.str("Username").unwrap_or("").to_string();
        let md5 = std::fs::read(map_path).map(|b| osm_render::bancho::md5_hex(&b)).unwrap_or_default();
        // the visual settings line: the map's own dim (stable's `DimLevel`), its flags (this session's visual-settings choices, else
        // osu!.db's), whether the background image loaded, whether there is an .osb
        let dim = ctx.dim_level.borrow().get(&folder).copied();
        let vflags = ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).map_or([false; 3], |d| [d.db_visual[0], d.db_visual[1], d.db_visual[2]]);
        let bg_shown = bm.background.as_ref().is_none_or(|f| osm_render::storyboard::find_ci(&folder, f).is_some());
        let visual = osm_render::submit::visual_line(dim, vflags, bg_shown, !osb_md5.is_empty());
        let wall = (ctx.t0.elapsed().as_secs_f64() * 1000.0 - now0) as i32;
        // more than 10 touch taps: the score gets TouchDevice (shown and kept by its ranking too)
        ctx.touch_device.set(flags.touch_device());
        if flags.touch_device() { s.mods |= osm_render::modselect::TD }
        let play = local_play(&s, &md5, &j, !passed, &rec, skip_boundary);
        own_osr = Some(play.osr());
        // stable's conditions that change during the play: past 8 s after the skip point and over 10,000 score, or passed, and some input
        let counts = (passed || (exit_song - skip_boundary > 8000 && s.score > 10000)) && flags.input_seen;
        if counts {
            // the aim-assist pattern sends −1 as the fail time
            let ft = if flags.aim_assist { -1 } else if passed { 0 } else { failed_at.unwrap_or(exit_song) };
            let sub = play.submission(passed, !passed && failed_at.is_none(), ft, wall, visual, osb_md5.clone());
            // a converted mania map ranks with 4 to 9 columns only
            let convert_keys = (mania && !osm_beatmap::mania::is_native(&bm)).then(|| osm_beatmap::mania::keys(&bm, mods));
            ctx.submitting.set(submit_play(ctx, map_path, mania, convert_keys, sub));
        }
    }
    // the Visual Settings drawer closes with the Player: changed settings give the map its slider's dim
    if vis_dirty { if let Some(v) = &visual { ctx.dim_level.borrow_mut().insert(folder.clone(), v.s.dim as i32); } }
    if watch_failed && win.is_open() { *ctx.watch_osr.borrow_mut() = own_osr; ctx.replay_to_end.set(true); let inputs = j.inputs.clone(); drop(engine); return game(win, ctx, map_path, Some(inputs)) }
    // stable keeps a Nightcore play's speed on the track, which sends song select back to the preview point
    let nightcore = mods & osm_render::modselect::NC != 0;
    if !nightcore { ctx.play_exit.set(Some((engine.song_time(), !to_rank))) }
    if to_rank && win.is_open() {
        // the music plays on under the ranking screen
        use osm_render::ranking::Action;
        // Auto plays as a replay in stable (replay mode on, score by "osu!"), so its result shows as a watched replay's
        match run_ranking(win, ctx, &bm, map_path, &j, replaying || generated, (replaying || generated).then_some(replay_player.as_str()), &engine, &rec, skip_boundary) {
            Action::Retry => return true,
            // (the play's own replay keeps the play's speeds)
            Action::Replay => { *ctx.watch_osr.borrow_mut() = own_osr; let inputs = j.inputs.clone(); drop(engine); ctx.keep_rates.set(true); return game(win, ctx, map_path, Some(inputs)) }
            _ => { if !nightcore { ctx.play_exit.set(Some((engine.song_time(), false))) } return false }
        }
    }
    ctx.retry_from_play.set(retry);
    retry && win.is_open()
}

/// A play as a local score: the ranking's counts and grade (F when `failed`), the recorder's replay and score frames.
fn local_play(s: &osm_render::ranking::Score, map_md5: &str, j: &osm_beatmap::judge::Judged, failed: bool, rec: &scores::Recorder, skip_boundary: i32) -> scores::Play {
    scores::Play {
        mode: if j.mania.is_some() { 3 } else if j.catch.is_some() { 2 } else if j.taiko.is_some() { 1 } else { 0 }, map_md5: map_md5.to_string(), player: s.player.clone(), n300: s.n300, n100: s.n100, n50: s.n50, geki: s.geki, katu: s.katu, miss: s.miss,
        score: s.score, max_combo: s.max_combo, perfect: s.perfect, mods: s.mods, grade: if failed { "F" } else { s.grade() }, ticks: scores::now_ticks(), hp: s.hp.clone(),
        frames: rec.replay(skip_boundary), ghosts: rec.ghosts.clone(), seed: PLAY_SEED.load(Relaxed), online_id: 0, target: s.target,
        speed: osm_beatmap::score::custom_rate(s.mods).then(|| osm_beatmap::score::rate(s.mods)) }
}

/// Sends a finished play to the server (stable's `Score.Submit`) when signed in, unless the map is known as not submitted (status 1),
/// or the mods can't rank (Auto, Target Practice; in mania Hard Rock, Random and co-op, and converts outside 4 to 9 columns).
/// Returns whether it was submitted (stable's `Score.Submit` ran, even without a sign-in: its ranking then waits for results that never come).
fn submit_play(ctx: &Ctx, map_path: &Path, mania: bool, convert_keys: Option<usize>, sub: osm_render::submit::Submission) -> bool {
    use osm_render::modselect::{AUTO, COOP, HR, RANDOM, TARGET};
    let ui = ctx.online.borrow();
    let not_submitted = ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).is_some_and(|d| d.status == 1);
    let mods = sub.score.mods;
    // (osmium's custom speed never submits)
    let unranked = mods & (AUTO | TARGET) != 0 || (mania && mods & (HR | RANDOM | COOP) != 0) || convert_keys.is_some_and(|k| !(4..=9).contains(&k)) || osm_beatmap::score::custom_rate(mods);
    if not_submitted || unranked { return false }
    // offline (no server) nothing is submitted, so no "Loading results..." either; signed out, stable still waits for one
    if !ui.net.enabled() { return false }
    // only with a sign-in does it go anywhere
    if !ctx.opts.borrow().has_login() { return true }
    // a pass beating the online personal best empties the map's leaderboard, so it's asked for again
    let key = (sub.score.map_md5.clone(), sub.score.mode);
    let beaten = sub.score.passed && ctx.leaderboards.borrow().boards.get(&key).and_then(|b| b.personal.as_ref()).is_some_and(|p| sub.score.score > p.score.score);
    if beaten { ctx.leaderboards.borrow_mut().boards.remove(&key); ctx.submitted.borrow_mut().push(key) }
    // the user panel says so until the submission is through (or new stats arrive)
    let busy = ctx.opts.borrow().l("Score_SubmittingScore");
    osm_render::bancho::update_me(|m| if let Some(m) = m { m.info = Some(busy) });
    *ctx.submission.borrow_mut() = None;
    ui.net.send(online::Cmd::Submit(Box::new(sub)));
    true
}

/// Applause on the ranking screen: more section results passed than failed. A result per break over 2880 ms that starts after the
/// first object and before the pass (only where the ruleset shows warning arrows, so not in mania, and not on the tutorial), and one at
/// the pass: real HP ≥ 100 (mania: ≥ 160 on its stage bar).
/// `last`: the last result's time; `hp`: real HP at a song time (`i32::MAX`: at the end).
fn applause(bm: &osm_beatmap::Beatmap, last: i32, hp: impl Fn(i32) -> f64, mania: bool) -> bool {
    let first = bm.hit_objects.first().map_or(0, |o| o.time);
    let pass_hp = if mania { 160.0 } else { 100.0 };
    let tutorial = bm.metadata.get("Title").map(String::as_str) == Some("osu! tutorial");
    let breaks = bm.breaks.iter().filter(|_| !mania && !tutorial);
    let passes: Vec<bool> = breaks.filter(|b| b.0 > first && b.0 < last && b.1 - b.0 > 2880).map(|b| hp(b.0) >= pass_hp).chain([hp(i32::MAX) >= pass_hp]).collect();
    passes.iter().filter(|&&p| p).count() > passes.iter().filter(|&&p| !p).count()
}

/// The ranking screen after a completed play (`replaying`: of a watched replay; `auto`: an Auto play). Returns how it was left.
/// `rec`: the play's recorder, `skip_boundary` its skip point (the saved replay).
#[allow(clippy::too_many_arguments)]
/// `player`: who played a watched replay (Auto: "osu!").
fn run_ranking(win: &mut Window, ctx: &Ctx, bm: &osm_beatmap::Beatmap, map_path: &Path, j: &osm_beatmap::judge::Judged, replaying: bool, player: Option<&str>, music: &osm_audio::Engine, rec: &scores::Recorder, skip_boundary: i32) -> osm_render::ranking::Action {
    close_options(ctx);
    use osm_render::ranking::{self, Ranking, Score};
    let mods = ctx.mods.get();
    let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str()).to_string();
    let (artist, title, version) = (m("Artist"), m("Title"), m("Version"));
    let (mania, catch, taiko) = (j.mania.is_some(), j.catch.is_some(), j.taiko.is_some());
    let mut s = Score::from_judged(j, if mania { 0 } else { ranking::max_combo(bm, j, mods) }, mods);
    // a mania score records the key mod of the key count played (none when it is the map's own)
    if mania { s.mods = osm_beatmap::mania::canonical_key_mods(bm, mods) }
    // "Artist - Title [Version]"
    s.title = format!("{}{}", if artist.is_empty() { title } else { format!("{artist} - {title}") }, if version.is_empty() { String::new() } else { format!(" [{version}]") });
    s.creator = m("Creator");
    s.pp = std::fs::read(map_path).ok().and_then(|b| s.performance(&b));
    let o = ctx.opts.borrow();
    // the cfg Username (the signed-in user's), else "Guest"; a watched replay's own player
    s.player = player.filter(|p| !p.is_empty()).map(str::to_string).unwrap_or_else(|| o.cfg.str("Username").filter(|u| !u.trim().is_empty()).unwrap_or("Guest").to_string());
    s.date = ranking::date_string(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64));
    // background darkness from the end of play: the outro counts as a break (PlayBg's break level)
    let level = o.cfg.num("DimLevel", 80.0).clamp(0.0, 100.0);
    let dark = (if o.cfg.bool("IHateHavingFun", false) { level } else { (level - 30.0).max(0.0) } / 100.0) as f32;
    drop(o);
    let bg = bm.background.as_ref().and_then(|f| std::fs::read(osm_render::storyboard::find_ci(map_path.parent()?, f)?).ok()).and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b))).map(Arc::new);
    // (taiko: no break results, and its pass result is the accuracy over 80 %)
    let applause = if taiko { s.accuracy() > 0.8 } else { applause(bm, j.events.last().map_or(0, |e| e.t), |t| j.hp_at(t), mania) };
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    let md5 = std::fs::read(map_path).map(|b| osm_render::bancho::md5_hex(&b)).unwrap_or_default();
    // the play as a local score: a passed play that is not watched, not Relax / Autopilot (stable's `loadLocalUserScore`)
    // (a custom speed isn't kept: scores.db has no place for the rate, the score would read as stable's DT / HT)
    let local = (!replaying && mods & (osm_render::modselect::RX | osm_render::modselect::AP) == 0 && !osm_beatmap::score::custom_rate(mods)).then(|| local_play(&s, &md5, j, false, rec, skip_boundary));
    // the map's local scores in this mode, before this play is added
    let mode = if mania { 3 } else if catch { 2 } else if taiko { 1 } else { 0 };
    let kept: Vec<osm_db::Score> = std::fs::read(ctx.inst.join("scores.db")).ok().and_then(|b| osm_db::parse_scores(&b).ok())
        .and_then(|(_, maps)| maps.into_iter().find(|m| m.0 == md5)).map(|(_, v)| v.into_iter().filter(|x| x.mode == mode).collect()).unwrap_or_default();
    // local rank (dry run): 1 + local scores scoring at least as much; −1 from 250 on
    let local_rank = { let better = kept.iter().filter(|x| x.score >= s.score).count(); if better >= 250 { -1 } else { better as i32 + 1 } };
    // the map's grade in this mode (osu!.db, the song select panels): a first grade, a better one when no local scores are kept,
    // else this play's when no kept score is as good (stable's `loadLocalUserScore`)
    if let Some(p) = &local {
        let new = ["XH", "SH", "X", "S", "A", "B", "C", "D"].iter().position(|g| *g == p.grade).unwrap_or(7) as u8;
        // (an online personal best decides first: a better score takes its grade)
        let pb = ctx.leaderboards.borrow().boards.get(&(md5.clone(), mode)).and_then(|b| b.personal.as_ref().map(|e| e.score.score));
        if let Some(d) = ctx.sets.borrow_mut().iter_mut().flatten().find(|d| d.path == map_path) {
            let slot = &mut d.grades[osm_render::select::db_grade_slot(mode as i32)];
            let take = match pb { Some(pb) => p.score > pb, None => *slot == 9 || (kept.is_empty() && new < *slot) || (!kept.is_empty() && !kept.iter().any(|x| x.score >= p.score)) };
            if take { *slot = new; d.grade = new }
        }
    }
    let (name, loc) = { let o = ctx.opts.borrow(); (o.cfg.str("Username").unwrap_or("").to_string(), o.strings().clone()) };
    // the map's local + online offsets, for the back chevron's beat on stable's audio clock
    let local_online = ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).map_or(0, |d| d.offsets.0 + d.offsets.1);
    let s_title = s.title.clone();
    // signed in or submitted: the dialog's online part (rating, the submission's results)
    let logged_in = ctx.opts.borrow().has_login();
    let retrieval = !replaying && ctx.submitting.get();
    let diff = ctx.sets.borrow().iter().flatten().find(|d| d.path == map_path).cloned();
    let setup = (!replaying && mods & (osm_render::modselect::RX | osm_render::modselect::AP) == 0 && (logged_in || retrieval)).then(|| ranking::OnlineSetup {
        logged_in, retrieval,
        done: retrieval.then(|| ctx.submission.borrow_mut().take_if(|s| s.0 == (md5.clone(), mode)).map(|s| s.1.unwrap_or_default())).flatten(),
        favourite: (diff.as_ref().is_some_and(|d| d.ids[1] > 0) && !name.is_empty()).then(|| diff.as_ref().is_some_and(|d| ctx.favourite_sets.borrow().contains(&d.ids[1]))),
        title: osm_render::replay_overlay::display_title(&artist, &m("Title"), &version, &map_path.file_name().unwrap_or_default().to_string_lossy()),
        creator: m("Creator"), title_full: diff.as_ref().map_or_else(|| s_title.clone(), |d| d.display_title_full(false)), mode,
        own_mode: if mania { osm_beatmap::mania::is_native(bm) } else if catch { bm.general.get("Mode").is_some_and(|m| m.trim() == "2") } else if taiko { bm.general.get("Mode").is_some_and(|m| m.trim() == "1") } else { true }, ranked: diff.as_ref().is_some_and(|d| d.status == 4),
    });
    let net = setup.as_ref().map(|st| RankNet {
        rate: st.logged_in.then(|| { let o = ctx.opts.borrow(); format!("{}/web/osu-rate.php?u={}&p={}&c={md5}", osm_render::bancho::web("osu"), o.cfg.str("Username").unwrap_or(""), o.password.clone().unwrap_or_default()) }),
        map: (md5.clone(), mode),
    });
    let rk = Ranking::new(s, &ctx.skin(), ctx.builtin, now, replaying, !j.inputs.is_empty(), bg, dark, ranking::DialogText { local_rank, name: &name, loc: &loc, online: setup });
    let export = |h: f32| match &local { Some(p) => ctx.export_replay(p, &s_title, h), None => ctx.not_implemented(h) };
    let (act, rk, _) = ranking_screen(win, ctx, bm, rk, replaying, applause, local_online, Some(music), &export, false, None, net);
    // leaving closes the ranking dialog (stable's `RankingDialog.Close`, which does nothing while a medal is still to be shown): the
    // online favourite is added when ticked, and the score kept under the name in its box, exported too when "Save replay" is ticked
    if rk.medals_seen() {
        if let (true, Some(true), Some(d)) = (retrieval, rk.favourite_choice(), diff.as_ref().filter(|d| !ctx.favourite_sets.borrow().contains(&d.ids[1]))) {
            ctx.favourite_sets.borrow_mut().insert(d.ids[1]);
            let (user, pw) = { let o = ctx.opts.borrow(); (o.cfg.str("Username").unwrap_or("").to_string(), o.password.clone().unwrap_or_default()) };
            let url = format!("{}/web/osu-addfavourite.php?u={user}&h={pw}&a={}", osm_render::bancho::web("osu"), d.ids[1]);
            let added = ctx.opts.borrow().l("RankingDialog_OnlineFavouriteAdded");
            let reply = osu_get(&url).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let (now, h) = (ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
            if reply.is_empty() { ctx.notice.borrow_mut().show(&added, 1000.0, now, h) } else { ctx.notice.borrow_mut().show(&reply, 2000.0, now, h) }
        }
        if let (Some(mut p), Some((name, save))) = (local.clone(), rk.dialog_choice()) {
            if !name.is_empty() && !logged_in { p.player = name }
            p.online_id = rk.online_score_id().unwrap_or(0);
            let h = win.get_size().1 as f32;
            if save { ctx.export_replay(&p, &s_title, h) }
            if local_rank > -1 { if let Err(e) = scores::save_local(ctx.inst, &p) { eprintln!("osmium: couldn't save the score: {e}") } }
        }
    }
    ctx.forget_boards(&md5);
    act
}

/// The online side of a play's ranking screen: the rating URL (signed in) and the play's map (MD5, mode) for its submission results.
struct RankNet { rate: Option<String>, map: (String, u8) }

impl Ctx<'_> {
    /// Leaving a ranking screen empties the map's online leaderboards (stable's `Beatmap.Scores.Clear()`): asked for again when shown.
    fn forget_boards(&self, md5: &str) {
        self.leaderboards.borrow_mut().boards.retain(|k, _| k.0 != md5);
        self.submitted.borrow_mut().extend((0..4).map(|m| (md5.to_string(), m)));
    }
}

/// A leaderboard score's ranking (stable: the score as the replay to show, then Rank): its result, Replay when its replay file is
/// there (then the replay's frames, mods and seed to watch are returned), F2 exports that file.
/// `online`: an online leaderboard score's (online id, the server has its replay): its replay is downloaded when asked for.
#[allow(clippy::too_many_arguments)]
fn saved_ranking(win: &mut Window, ctx: &Ctx, sc: &osm_db::Score, online: Option<(i64, bool)>, map_path: &Path, music: Option<&osm_audio::Engine>, local_online: i32) -> Option<(Vec<Input>, i32, i32, String, i32, (i64, bool))> {
    use osm_render::ranking::{self, Action, Ranking, Score};
    close_options(ctx);
    let bytes = std::fs::read(map_path).ok()?;
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&bytes));
    let rp = scores::replay_path(ctx.inst, &sc.beatmap_md5, sc.timestamp_ticks);
    let osr = std::fs::read(&rp).ok().filter(|_| online.is_none()).and_then(|b| osm_db::parse_osr(&b).ok());
    let mut s = Score::from_saved(osr.as_ref().map_or(sc, |r| &r.score));
    let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str()).to_string();
    s.title = osm_render::replay_overlay::display_title(&m("Artist"), &m("Title"), &m("Version"), &map_path.file_name().unwrap_or_default().to_string_lossy());
    s.creator = m("Creator");
    s.pp = s.performance(&bytes);
    let title = s.title.clone();
    let dark = { let o = ctx.opts.borrow(); let level = o.cfg.num("DimLevel", 80.0).clamp(0.0, 100.0); (if o.cfg.bool("IHateHavingFun", false) { level } else { (level - 30.0).max(0.0) } / 100.0) as f32 };
    let bg = bm.background.as_ref().and_then(|f| std::fs::read(osm_render::storyboard::find_ci(map_path.parent()?, f)?).ok()).and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b))).map(Arc::new);
    let loc = ctx.opts.borrow().strings().clone();
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    let has_replay = online.map_or(osr.as_ref().is_some_and(|r| !r.frames.is_empty()), |o| o.1);
    let mut rk = Ranking::new(s, &ctx.skin(), ctx.builtin, now, true, has_replay, bg, dark, ranking::DialogText { local_rank: -1, name: "", loc: &loc, online: None });
    rk.online_replay = online.is_some();
    let export = |h: f32| ctx.export_saved(&rp, sc, &title, h);
    let (act, _, fetched) = ranking_screen(win, ctx, &bm, rk, true, false, local_online, music, &export, true, online.map(|o| (o.0, sc.mode)), None);
    ctx.forget_boards(&sc.beatmap_md5);
    // an online score's replay: the downloaded frames with the score (stable's online scores carry the game's version)
    let r = match fetched { Some((frames, seed)) => osm_db::Replay { score: osm_db::Score { version: osm_assets::game_build(), ..sc.clone() }, frames, seed }, None => osr? };
    if act != Action::Replay { return None }
    // (osmium's own: the port lacks them, so it says so before the replay goes wrong)
    let missing = osm_render::modselect::unsupported_mods(r.score.lazer_info.as_deref());
    if !missing.is_empty() {
        let (now, h) = (ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        ctx.notes.borrow_mut().show(&unsupported_text(&missing), [255, 140, 0], 8000.0, None, now, h);
    }
    // osmium's own: a replay made at a custom speed (its .osr says so) plays at it
    if let Some(x) = r.score.speed.filter(|_| osm_render::extras::enabled()) { let (dt, ht) = osm_beatmap::score::rates_with(r.score.mods, x); osm_beatmap::score::set_rates(dt, ht); ctx.keep_rates.set(true) }
    *ctx.watch_osr.borrow_mut() = Some(osm_db::write_score(&osm_db::Score { replay_data: osm_db::compress_replay(&r.frames, r.seed), ..r.score.clone() }));
    // a mania frame's x is the key value: back to held columns (the skin's special column on the right shifts them)
    let stage = (r.score.mode == 3).then(|| {
        let keys = osm_beatmap::mania::keys(&bm, r.score.mods);
        let c = osm_render::mania::StageConfig::new(&ctx.sprites().ini, keys);
        osm_beatmap::mania::Stage::new(keys, c.split(r.score.mods), c.special)
    });
    let inputs = r.frames.iter().map(|f| match &stage {
        // y: the frame's scroll speed
        Some(st) => Input { t: f.time, x: 0.0, y: f.y, keys: scores::mania_keys(f.x as i32, st.columns, st.special_right()) & ((1 << st.columns) - 1) },
        None => Input { t: f.time, x: f.x, y: f.y, keys: f.buttons },
    }).collect();
    Some((inputs, r.score.mods, r.seed, r.score.player.clone(), r.score.version, online.map_or((sc.online_id, false), |o| (o.0, true))))
}

/// The notice for a replay with mods osmium doesn't have (`modselect::unsupported_mods`).
fn unsupported_text(missing: &[String]) -> String {
    format!("This replay uses {} osmium doesn't have: {}. It may not play back as it was recorded.", if missing.len() == 1 { "a mod" } else { "mods" }, missing.join(", "))
}

/// The ranking screen's loop for `rk` until it is left: the applause (or the animations skipped for a watched replay), the music's
/// beat for the back button (`music`: the track playing on, if any), F2 = `export`. Returns how it was left, and the screen.
#[allow(clippy::too_many_arguments)]
/// `from_select`: opened over song select (which holds the library), so imports and dropped files wait until it is back. `online`: an
/// online score's (online id, mode): its Replay downloads the replay (`osu-getreplay.php`), returned with the seed when it has frames.
fn ranking_screen(win: &mut Window, ctx: &Ctx, bm: &osm_beatmap::Beatmap, mut rk: osm_render::ranking::Ranking, replaying: bool, applause: bool, local_online: i32, music: Option<&osm_audio::Engine>, export: &dyn Fn(f32), from_select: bool, online: Option<(i64, u8)>, net: Option<RankNet>) -> (osm_render::ranking::Action, osm_render::ranking::Ranking, Option<(Vec<osm_db::Frame>, i32)>) {
    use osm_render::ranking::Action;
    // a score opened from song select was played at stable's speeds
    if from_select { osm_beatmap::score::set_rates(osm_beatmap::score::STABLE_RATES.0, osm_beatmap::score::STABLE_RATES.1) }
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    // its sounds stop when the screen goes (applause + every sample)
    let sfx = osm_audio::Engine::start(None, 0.0);
    let play = |n: &str| { let (n, pan) = ctx.ui_voice(n); if let Some(s) = ctx.bank.named(n) { sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan }]) } };
    if replaying { rk.skip(now) } else if applause { play("!applause") }
    ctx.fade_in();
    ctx.music_cap.set(50.0);
    let (mut hist, mut leaving): (Vec<Input>, Option<Action>) = (vec![], None);
    // an online replay: its download (the result comes back on the channel) and the frames once they arrived
    let (dl_tx, dl_rx) = std::sync::mpsc::channel::<Option<Vec<u8>>>();
    let mut fetched: Option<(Vec<osm_db::Frame>, i32)> = None;
    // the dialog's requests: rating check / vote answers (vote?, body), medal images (file, image)
    let (rate_tx, rate_rx) = std::sync::mpsc::channel::<(bool, Option<String>)>();
    let (medal_tx, medal_rx) = std::sync::mpsc::channel::<(String, Option<osm_assets::Image>)>();
    let fetch = |url: String, tx: std::sync::mpsc::Sender<(bool, Option<String>)>, vote: bool| { std::thread::spawn(move || { let _ = tx.send((vote, osu_get(&url).map(|b| String::from_utf8_lossy(&b).into_owned()))); }); };
    if let Some(url) = net.as_ref().and_then(|n| n.rate.clone()) { fetch(url, rate_tx.clone(), false) }
    let act = loop {
        win.update();
        // closing the window leaves to song select (Rank case), whatever the screen was leaving to
        if win.take_close_request() { leaving = Some(Action::Back); ctx.fade_out(false) }
        if !win.is_open() { break Action::Back }
        ctx.watch_songs(win, false);
        if !from_select { ctx.poll_import(win, None); }
        let dropped = if from_select { vec![] } else { win.take_dropped() };
        if leaving.is_none() && ctx.preview_play.borrow().is_some() { leaving = Some(Action::Back); ctx.fade_out(false) }
        // the beatmap dialog's "Go to map": on to song select
        if leaving.is_none() && ctx.goto_set.get().is_some() { ctx.to_menu.set(false); leaving = Some(Action::Back); ctx.fade_out(false) }
        match ctx.open_files(win, &dropped, Screen::Rank) {
            Goto::Stay => {}
            g => { ctx.to_menu.set(g == Goto::Menu); if leaving.is_none() { leaving = Some(Action::Back); ctx.fade_out(false) } }
        }
        let (w, h) = win.get_size();
        if w == 0 || h == 0 { std::thread::sleep(Duration::from_millis(16)); continue }
        // stable's Rank mode: the wheel only changes the volume with Alt or the overlay shown, so it scrolls
        ctx.screen.set(Screen::Rank);
        let taken = ctx.volume(win, volume::Mode::Select, &sfx, &ctx.bank);
        // the beatmap dialog's preview pauses the music here too (stable: every mode but osu!direct and Play)
        ctx.preview_hold(music);
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        let mut keys = vec![];
        for (k, c) in [(Key::Enter, '\n'), (Key::NumpadEnter, '\n'), (Key::Space, '\n'), (Key::Escape, '\x1b')] { if win.is_key_pressed(k) { keys.push(c) } }
        // F2 exports the replay to Replays/
        // (no key presses reach the screen while it fades out)
        if !taken.keys && leaving.is_none() && win.is_key_pressed(Key::F2) { export(h as f32) }
        if ctx.opts_took.get() { keys.clear() }
        // no beats once the track has ended (stable's audio clock stops there)
        rk.beat = music.filter(|m| !m.music_ended()).and_then(|m| osm_render::menu::audio_clock(bm, clock_offset(bm.format_version, local_online, &ctx.opts.borrow().cfg), m.song_time())).map(|c| (c.sync_beat, c.beat_len));
        // fading out, the screen still updates (hovers, wheel, releases); new presses and keys stop (`Ranking::leaving`)
        rk.leaving = leaving.is_some();
        {
            let (sounds, a) = rk.update(now, win.get_mouse_pos(), win.mouse_buttons(), if taken.wheel { 0.0 } else { win.wheel() }, &keys, (w, h), taken.mouse);
            // the hover sound goes through stable's 50 ms UI throttle
            // the leaving sound ("menuback"/"menuhit") goes on the engine that outlives screens: `sfx` stops when this screen goes
            for n in sounds { if a != Action::None { let (n, pan) = ctx.ui_voice(n); if let Some(s) = ctx.bank.named(n) { ctx.ui_sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan }]) } } else if n != "click-short" || ctx.ui_sound() { play(n) } }
            if a == Action::FetchReplay {
                // stable's online replay load: "Downloading replay data..." (centre, 10 s), the screen half black until it's back
                if let Some((id, mode)) = online {
                    ctx.notice.borrow_mut().show("Downloading replay data...", 10000.0, now, h as f32);
                    rk.replay_loading(true);
                    let (user, pw) = { let o = ctx.opts.borrow(); (o.cfg.str("Username").unwrap_or("").to_string(), o.password.clone().unwrap_or_default()) };
                    let url = format!("{}/web/osu-getreplay.php?c={id}&m={mode}&u={user}&h={pw}", osm_render::bancho::web("osu"));
                    let tx = dl_tx.clone();
                    std::thread::spawn(move || { let _ = tx.send(http_get(&url)); });
                }
            } else if a != Action::None && leaving.is_none() { leaving = Some(a); ctx.fade_out(false) }
        }
        // the download's result: frames → watched ("menuhit"); none → "Replay data is not available for this play!" (2 s), the button goes
        if let Ok(body) = dl_rx.try_recv() {
            match body.and_then(|b| osm_db::parse_replay_data(&b).ok()).filter(|f| !f.0.is_empty()) {
                // (even after Back was pressed: stable's callback changes mode all the same)
                Some(f) => {
                    ctx.notice.borrow_mut().clear(now);
                    let (n, pan) = ctx.ui_voice("menuhit");
                    if let Some(s) = ctx.bank.named(n) { ctx.ui_sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan }]) }
                    fetched = Some(f);
                    if leaving.replace(Action::Replay).is_none() { ctx.fade_out(false) }
                }
                None => { ctx.notice.borrow_mut().show("Replay data is not available for this play!", 2000.0, now, h as f32); rk.replay_unavailable(now) }
            }
        }
        // the dialog's online side
        if let Some(n) = &net {
            for (vote, body) in rate_rx.try_iter() { if vote { rk.vote_reply(now, body.as_deref()) } else { rk.rating_reply(now, body.as_deref()) } }
            let done = ctx.submission.borrow_mut().take_if(|s| s.0 == n.map);
            if let Some((_, body)) = done { rk.submission_done(now, body.as_deref(), w as f32 / (h as f32 / 480.0)) }
            for (file, img) in medal_rx.try_iter() { rk.medal_image(now, &file, img) }
            for out in rk.take_online() {
                use osm_render::ranking::OnlineOut as O;
                match out {
                    O::Vote(v) => if let Some(url) = &n.rate { fetch(format!("{url}&v={v}"), rate_tx.clone(), true) },
                    O::OpenUrl(u) => open_url(&u),
                    O::RefreshStats => { osm_render::bancho::update_me(|m| if let Some(m) = m { m.flash = Some(Instant::now()) }); ctx.online.borrow().net.send(online::Cmd::RequestStats) }
                    O::UserLog(t) => { let mut o = ctx.opts.borrow_mut(); ctx.chat.borrow_mut().user_log(&t, &mut o.cfg, now) }
                    O::OnlineId(_) => {}
                    O::Notify(t) => ctx.notes.borrow_mut().show(&t, [255, 0, 0], 5000.0, None, now, h as f32),
                    O::Medal(name) => {
                        // `Data/a/dynamic_sprite_<name>[@2x].png`, downloaded from the asset server when missing
                        let file = format!("{name}{}.png", if ctx.skin().hires { "@2x" } else { "" });
                        let path = ctx.inst.join("Data").join("a").join(format!("dynamic_sprite_{file}"));
                        let url = format!("{}/medals/client/{file}", osm_render::bancho::web("assets"));
                        let tx = medal_tx.clone();
                        std::thread::spawn(move || {
                            let bytes = std::fs::read(&path).ok().or_else(|| { let b = osu_get(&url)?; let _ = std::fs::create_dir_all(path.parent()?); std::fs::write(&path, &b).ok()?; Some(b) });
                            let _ = tx.send((name, bytes.and_then(|b| osm_assets::decode_any(&b))));
                        });
                    }
                    O::Sound(n) => play(n),
                }
            }
            if let Some(t) = rk.online_tooltip() { ctx.tip.borrow_mut().set(Some(&t), now) }
        }
        if ctx.faded() { break leaving.unwrap_or(Action::Back) }
        ctx.music_level(music);
        if ctx.reskin() { rk.reskin(&ctx.skin(), ctx.builtin) }
        let mut cv = rk.draw(now, (w, h));
        // a medal dialog (a pDialog): with Shaders, the bloom renderer's extra pass at 0.004 and the backdrop's alpha
        if let Some(a) = rk.medal_bloom(now).filter(|_| ctx.opts.borrow().cfg.bool("Shaders", false)) { cv.cmds.push(osm_render::draw::Cmd::Bloom { mag: 0.004, alpha: a, redtint: 0.0, additive: false }) }
        let (mx, my) = win.get_mouse_pos();
        track_cursor(&mut hist, Input { t: now as i32, x: mx, y: my, keys: if taken.mouse { 0 } else { win.mouse_buttons() } });
        osm_render::skinned::draw_cursor_inputs(&mut cv, &ctx.sprites(), &hist, now as i32, h as f32 / 480.0, |x, y| (x, y));
        ctx.present(win, cv);
        ctx.limit(win);
    };
    ctx.music_cap.set(100.0);
    (act, rk, fetched)
}

#[cfg(test)]
mod tests {
    #[test]
    fn applause_counts_breaks_only_outside_mania() {
        let bm = osm_beatmap::parse("osu file format v14\n[Events]\n2,2000,6000\n2,8000,12000\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,1,0\n256,192,7000,1,0\n256,192,13000,1,0\n");
        // healthy at both breaks, low at the end
        let hp = |t: i32| if t == i32::MAX { 120.0 } else { 200.0 };
        assert!(super::applause(&bm, 13000, hp, false));
        // mania: only the end (120 < 160) decides
        assert!(!super::applause(&bm, 13000, hp, true));
    }

    /// Ratings calculated in a session survive a restart: with no osu!.db one is made holding them, and the next scan reads them back.
    #[test]
    fn star_ratings_are_saved_to_a_new_osu_db() {
        let inst = std::env::temp_dir().join(format!("osmium-db-test-{}", std::process::id()));
        let set = inst.join("Songs").join("1 A - T");
        std::fs::create_dir_all(&set).unwrap();
        std::fs::write(set.join("A - T (m) [Hard].osu"), "osu file format v14\n[General]\nAudioFilename: a.mp3\nMode: 0\n[Metadata]\nTitle:T\nArtist:A\nCreator:m\nVersion:Hard\n[Difficulty]\nOverallDifficulty:7\n[TimingPoints]\n0,500,4,1,0,100,1,0\n100,-50,4,1,0,100,0,0\n[HitObjects]\n256,192,1000,1,0\n100,100,2000,1,0\n").unwrap();
        let mut sets = osm_render::select::scan(&inst, "Title");
        assert!(sets[0][0].stars_by[0].is_none());
        sets[0][0].mod_stars_by[0] = vec![(0, 1.25), (64, 1.5)];
        sets[0][0].grades = [3, 9, 9, 9];
        super::save_db(&inst, &sets, &[], "me").unwrap();
        let db = osm_db::parse_osu_db(&std::fs::read(inst.join("osu!.db")).unwrap()).unwrap();
        let e = &db.beatmaps[0];
        assert_eq!((db.player.as_str(), db.folder_count, e.folder.as_str(), e.audio_file.as_str(), e.timing_points.len(), e.circles, e.od, e.ar), ("me", 1, "1 A - T", "a.mp3", 1, 2, 7.0, 7.0));
        let again = osm_render::select::scan(&inst, "Title");
        assert_eq!((again[0][0].stars_by[0], again[0][0].grades[0], again[0][0].md5.len()), (Some(1.25), 3, 32));
        // nothing changed: the file stays as it is
        let before = std::fs::read(inst.join("osu!.db")).unwrap();
        super::save_db(&inst, &again, &[], "me").unwrap();
        assert_eq!(std::fs::read(inst.join("osu!.db")).unwrap(), before);
        std::fs::remove_dir_all(&inst).unwrap();
    }

    #[test]
    fn portal_backends() {
        let portal = |name: &str, ifaces: &str, use_in: &str| (name.to_string(), format!("[portal]\nDBusName=x\nInterfaces={ifaces}\nUseIn={use_in}\n"));
        let fc = "org.freedesktop.impl.portal.FileChooser;org.freedesktop.impl.portal.Settings;";
        let installed = [portal("gtk", fc, "gnome"), portal("kde", fc, "KDE"), portal("hyprland", "org.freedesktop.impl.portal.Screenshot;", "wlroots;Hyprland;"), portal("xapp", "org.freedesktop.impl.portal.Settings;", "XFCE")];
        let pick = |conf: Option<&str>, desktop: &str| super::chooser_backend(conf, &installed, &[desktop.to_string()]);
        // KDE's, XFCE's and Hyprland's shipped configs
        assert_eq!(pick(Some("[preferred]\ndefault=kde\norg.freedesktop.impl.portal.Settings=kde;gtk;\n"), "KDE").as_deref(), Some("kde"));
        assert_eq!(pick(Some("[preferred]\ndefault=gtk;\norg.freedesktop.impl.portal.Settings=xapp;gtk;\n"), "XFCE").as_deref(), Some("gtk"));
        assert_eq!(pick(Some("[preferred]\ndefault=hyprland;gtk"), "Hyprland").as_deref(), Some("gtk"));
        // the Hyprland backend has no file chooser: the next one decides
        assert_eq!(pick(Some("[preferred]\ndefault=hyprland;kde\n"), "Hyprland").as_deref(), Some("kde"));
        assert_eq!(pick(Some("[preferred]\ndefault=kde\norg.freedesktop.impl.portal.FileChooser=gtk\n"), "KDE").as_deref(), Some("gtk"));
        assert_eq!(pick(Some("[preferred]\ndefault=none\n"), "KDE"), None);
        assert_eq!(pick(Some("[preferred]\ndefault=*\n"), "KDE").as_deref(), Some("kde"));
        // no config: by UseIn
        assert_eq!(pick(None, "KDE").as_deref(), Some("kde"));
        assert_eq!(pick(None, "Hyprland"), None);
    }

    #[test]
    fn picked_colours_parse() {
        assert_eq!(super::parse_picked_colour("rgb(1,2,3)"), Some([1, 2, 3]));
        assert_eq!(super::parse_picked_colour("rgba(10,20,30,0.5)"), Some([10, 20, 30]));
        assert_eq!(super::parse_picked_colour("#ff8000"), Some([255, 128, 0]));
        assert_eq!(super::parse_picked_colour("#ffff80800000"), Some([255, 128, 0]));
        assert_eq!(super::parse_picked_colour("nope"), None);
    }

    #[test]
    fn display_name_is_the_set() {
        let mut d = osm_render::select::Diff { artist: "A".into(), title: "T".into(), version: "Hard".into(), path: "x/y [Hard].osu".into(), ..Default::default() };
        assert_eq!(super::display_name(&d), "A - T");
        d.artist.clear();
        assert_eq!(super::display_name(&d), "T");
        d.title.clear();
        assert_eq!(super::display_name(&d), "y [Hard].osu");
    }
    fn cfg(kv: &[(&str, &str)]) -> super::options::Cfg { let mut c = super::options::Cfg::default(); for (k, v) in kv { c.set(k, v.to_string()) } c }

    #[test]
    fn screen_setups_like_stable() {
        use super::{screen_setup, Display};
        let (desk, modes) = ((2560, 1440), [(800, 600), (1920, 1080), (2560, 1440), (1280, 720)]);
        // defaults: fullscreen, letterboxed at the native size = borderless over the desktop
        let mut c = cfg(&[]);
        let (s, failed) = screen_setup(&mut c, desk, &modes, None);
        assert_eq!((s.display, s.game, s.at, failed), (Display::Borderless, (2560, 1440), (0, 0), false));
        assert_eq!(c.str("WidthFullscreen"), Some("2560"));
        // letterboxed 1280x720 at the bottom-right corner
        let mut c = cfg(&[("WidthFullscreen", "1280"), ("HeightFullscreen", "720"), ("LetterboxPositionX", "100"), ("LetterboxPositionY", "-100")]);
        assert_eq!(screen_setup(&mut c, desk, &modes, None).0.at, (1280, 720));
        // fullscreen without letterboxing: exclusive; a size without a mode falls back to the desktop's
        let mut c = cfg(&[("Letterboxing", "0"), ("WidthFullscreen", "1920"), ("HeightFullscreen", "1080")]);
        assert_eq!(screen_setup(&mut c, desk, &modes, None).0.display, Display::Exclusive(1920, 1080));
        let mut c = cfg(&[("Letterboxing", "0"), ("WidthFullscreen", "1600"), ("HeightFullscreen", "900")]);
        assert_eq!(screen_setup(&mut c, desk, &modes, None), (super::Setup { display: Display::Exclusive(2560, 1440), game: (2560, 1440), at: (0, 0), letterbox: false }, true));
        // windowed: the cfg size (no taller than 0.8 of the width); unset = the desktop's, which is borderless
        let mut c = cfg(&[("Fullscreen", "0"), ("Width", "1000"), ("Height", "1000")]);
        assert_eq!(screen_setup(&mut c, desk, &modes, None).0.display, Display::Windowed(1000, 800));
        let mut c = cfg(&[("Fullscreen", "0")]);
        assert_eq!(screen_setup(&mut c, desk, &modes, None).0.display, Display::Borderless);
        // letterboxing larger than the desktop turns it off
        let mut c = cfg(&[("Fullscreen", "0"), ("Letterboxing", "1"), ("Width", "3000"), ("Height", "1500")]);
        let _ = screen_setup(&mut c, desk, &modes, None);
        assert_eq!(c.str("Letterboxing"), Some("0"));
    }

    #[test]
    fn resolution_list_like_stable() {
        let modes = [(640, 480), (800, 600), (1920, 1080), (1920, 1080), (2560, 1440)];
        let l = |k: &str| k.trim_start_matches("Options_Graphics_Resolution").to_string();
        // fullscreen, not letterboxed: the monitor's modes only, the largest marked native
        let (list, sel) = super::resolution_options(&modes, true, false, (2560, 1440), (1920, 1080), l);
        let rows: Vec<&str> = list.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(rows, ["Standard", "800x600", "Widescreen", "1920x1080", "2560x1440 Native"]);
        assert_eq!(sel, "1920x1080");
        // windowed: the standard sizes too, up to the desktop, the desktop's marked borderless; an odd size is custom
        let (list, sel) = super::resolution_options(&modes, false, false, (1920, 1080), (1000, 700), l);
        assert!(list.iter().any(|r| r.0 == "1920x1080 Borderless") && !list.iter().any(|r| r.1 == "2560x1440"));
        assert_eq!((list.last().unwrap().0.as_str(), sel.as_str()), ("1000x700 (Options_Graphics_CustomResolution)", "1000x700"));
    }
}

/// Add a frame to a live cursor history (wall ms) and drop those over 700 ms old. A frame equal to the last one adds nothing: loops
/// faster than 1 kHz would otherwise fill the history with copies, which every cursor draw walks.
fn track_cursor(hist: &mut Vec<Input>, i: Input) {
    if hist.last() != Some(&i) { hist.push(i) }
    hist.drain(..hist.partition_point(|p| p.t < i.t - 700));
}

/// stable's frame limiter: each frame sleeps whole ms up to the frame period, carrying the sub-ms remainder and the
/// oversleep into the next frame's sleep; a late frame starts the next period from its overshoot.
#[derive(Default)]
struct Limiter { last: f64, err: f64 }

impl Limiter {
    fn wait(&mut self, t0: Instant, period: f64) {
        let ms = || t0.elapsed().as_secs_f64() * 1000.0;
        let mut now = ms();
        if period > 0.0 && period.is_finite() {
            if now - self.last < period {
                let rest = period - (now - self.last);
                let mut sleep = rest.floor();
                self.err += rest - sleep;
                let carry = self.err.round().max(-sleep);
                self.err -= carry;
                sleep += carry;
                if sleep > 0.0 { std::thread::sleep(Duration::from_millis(sleep as u64)) }
                let after = ms();
                self.err += sleep - (after - now);
                now = after;
            } else { self.err = -(now - self.last - period) }
        }
        self.last = now;
    }

    /// ms until `due` turns true (≤ 0: due now; 0 when unlimited).
    fn until_due(&self, now: f64, period: f64) -> f64 { if period > 0.0 && period.is_finite() { self.last + period - self.err - now } else { 0.0 } }

    /// `wait` for a loop that can't sleep a whole frame: due once the period (less the carried error) has passed since the last frame.
    fn due(&mut self, now: f64, period: f64) -> bool {
        if !(period > 0.0 && period.is_finite()) { self.last = now; return true }
        let late = now - self.last - (period - self.err);
        if late < 0.0 { return false }
        // the overshoot shortens the next period, but never by more than one
        self.err = late.min(period);
        self.last = now;
        true
    }
}

#[cfg(test)]
mod limiter_tests {
    use super::Limiter;

    #[test]
    fn due_paces_at_the_period_on_a_1ms_loop() {
        let mut l = Limiter::default();
        let frames = (0..10_000).filter(|&t| l.due(t as f64, 1000.0 / 480.0)).count();
        // 10 s at 480 frames/s
        assert!((4790..=4810).contains(&frames), "{frames}");
        let mut l = Limiter::default();
        assert!((119..=120).contains(&(0..=1000).filter(|&t| l.due(t as f64, 1000.0 / 120.0)).count()));
    }
}
