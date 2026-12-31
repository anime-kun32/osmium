//! osmium on Android: the NativeActivity's entry point, which sets up the app's data folder, then runs the game of the `osmium` binary.
#![cfg(target_os = "android")]

#[path = "../../osm-render/src/bin/osmium/main.rs"]
#[allow(unused_attributes)]
mod game;

use std::{
    ffi::{c_char, c_int, CString},
    fs,
    io::BufRead,
};
use winit::platform::android::activity::{AndroidApp, WindowManagerFlags};

#[no_mangle]
fn android_main(app: AndroidApp) {
    log_output();
    // the data folder (Songs, Skins, cfg, dbs and the game files): the app's folder on shared storage, which a computer sees over USB
    // (Android/data/<app>/files), else its private one
    let Some(dir) = app
        .external_data_path()
        .or_else(|| app.internal_data_path())
    else {
        eprintln!("osmium: no data folder");
        return;
    };
    if let Err(e) = fs::create_dir_all(&dir).and_then(|_| std::env::set_current_dir(&dir)) {
        eprintln!("osmium: {}: {e}", dir.display());
        return;
    }
    std::env::set_var("OSMIUM_DATA", &dir);
    // temporary files (Android's default, /data/local/tmp, isn't the app's to write): in the data folder, so what is unpacked there (a
    // beatmap import) moves into Songs without a copy; emptied at each start
    let tmp = dir.join(".tmp");
    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::create_dir_all(&tmp);
    std::env::set_var("TMPDIR", &tmp);
    // no environment to set on Android: a `frame-stats.txt` in the data folder turns on OSM_FRAME_STATS (to the system log), and an
    // `env.txt` sets variables (KEY=VALUE lines; OSMIUM_ARGS = the command line, tab-separated, e.g. a map to play)
    if dir.join("frame-stats.txt").is_file() {
        std::env::set_var("OSM_FRAME_STATS", "1")
    }
    for line in fs::read_to_string(dir.join("env.txt"))
        .unwrap_or_default()
        .lines()
    {
        if let Some((k, v)) = line.split_once('=') {
            std::env::set_var(k.trim(), v.trim())
        }
    }
    // osu!direct's source (no command line to pass `--mirror`): the hinai mirror, as the browser build
    std::env::set_var("OSMIUM_MIRROR", "https://mirror.hinamizawa.ai");
    // a game: the screen stays on while it is in front (no touches during a break, a replay or a storyboard)
    app.set_window_flags(
        WindowManagerFlags::KEEP_SCREEN_ON,
        WindowManagerFlags::empty(),
    );
    let _ = osm_render::window::ANDROID_APP.set(app);
    game::main();
}

/// The game's stdout and stderr go to the system log (logcat, tag "osmium").
fn log_output() {
    #[link(name = "log")]
    extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return;
    }
    unsafe {
        libc::dup2(fds[1], 1);
        libc::dup2(fds[1], 2);
    }
    let read = unsafe { <fs::File as std::os::fd::FromRawFd>::from_raw_fd(fds[0]) };
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(read)
            .split(b'\n')
            .map_while(Result::ok)
        {
            let Ok(text) = CString::new(line) else {
                continue;
            };
            // ANDROID_LOG_INFO
            unsafe { __android_log_write(4, c"osmium".as_ptr(), text.as_ptr()) };
        }
    });
}
