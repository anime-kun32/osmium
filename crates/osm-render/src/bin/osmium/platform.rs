use super::*;

/// Run `copy` with the same arguments in place of this process; returns only if it can't be started.
/// stable's handling of an unhandled error: the crash window, then the game ends (exit code −1). Any thread's panic shows it (stable catches
/// every thread's unhandled exceptions), the first one only, with the panic and its full backtrace as the error text. The window runs as
/// a new process of this binary (`--crash <report file>`), so it works whatever state the game's window and threads are in; the game
/// itself ends once that process has started, closing its window.
pub(crate) fn crash_window_on_panic() {
    let print = std::panic::take_hook();
    #[cfg(any(target_os = "wasi", target_os = "cafe"))]
    let game_thread = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        print(info);
        static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if SHOWN.swap(true, Relaxed) {
            return;
        }
        osm_render::crash::mark_crashed();
        let p = info.payload();
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "Box<dyn Any>".into());
        let at = info
            .location()
            .map_or(String::new(), |l| format!(" at {l}"));
        // "report an issue..." opens this project's issue tracker (stable: the bug forum of the server's website)
        let report = if osm_render::extras::enabled() {
            "https://github.com/nmac101/osmium/issues".to_string()
        } else {
            format!(
                "{}/forum/viewtopic.php?f=5&t=576",
                osm_render::bancho::web("osu")
            )
        };
        // the browser: no other process to show it; the game's thread does, at once when it is the one that crashed, else at its
        // next window update (this thread then ends alone). No backtrace there (the page's build carries no debug info).
        #[cfg(target_os = "wasi")]
        {
            let error = format!(
                "thread '{}' panicked{at}:\n{msg}",
                std::thread::current().name().unwrap_or("<unnamed>")
            );
            osm_render::crash::set_screen(Box::new(move || show_crash(&report, &error)));
            if std::thread::current().id() == game_thread {
                osm_render::crash::run_screen()
            }
            return;
        }
        // the Wii U: the same, but a panic aborts once this hook returns, so another thread waits here while the game's thread shows it
        #[cfg(target_os = "cafe")]
        {
            let error = format!(
                "thread '{}' panicked{at}:\n{msg}",
                std::thread::current().name().unwrap_or("<unnamed>")
            );
            osm_render::crash::set_screen(Box::new(move || show_crash(&report, &error)));
            if std::thread::current().id() == game_thread {
                osm_render::crash::run_screen()
            }
            loop {
                std::thread::sleep(Duration::from_secs(1))
            }
        }
        // Android: the panic and its backtrace go to the system log and the app closes
        // shortcut: no crash window on Android (it is a second window, and an app has one); show it in the game's window like the browser build when wanted
        #[cfg(target_os = "android")]
        {
            let _ = (report, msg, at);
            eprintln!("{}", std::backtrace::Backtrace::force_capture());
            std::process::exit(-1)
        }
        #[cfg(not(any(target_os = "wasi", target_os = "cafe", target_os = "android")))]
        {
            let error = format!(
                "thread '{}' panicked{at}:\n{msg}\nstack backtrace:\n{}",
                std::thread::current().name().unwrap_or("<unnamed>"),
                std::backtrace::Backtrace::force_capture()
            );
            let file =
                std::env::temp_dir().join(format!("osmium-crash-{}.txt", std::process::id()));
            let mut c = std::process::Command::new(std::env::current_exe().unwrap_or_default());
            // a restart from the window keeps this run's server
            match osm_render::bancho::server() {
                Some(s) => {
                    c.env("OSMIUM_SERVER", s);
                }
                None => {
                    c.env_remove("OSMIUM_SERVER");
                }
            }
            // the game ends as soon as the window's process is started, so its own window closes (it would sit frozen behind the crash window)
            let started = std::fs::write(&file, format!("{report}\n{error}")).is_ok()
                && c.arg("--crash").arg(&file).spawn().is_ok();
            if !started {
                fatal(&error)
            }
            std::process::exit(-1)
        }
    }));
}

/// The crash window for the report `file` (the report link, then the error text), then exit. "restart osu!" starts the game again
/// (stable restarts through its updater's repair).
pub(crate) fn crash_window(file: &Path) -> ! {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    let (report, error) = text.split_once('\n').unwrap_or(("", &text));
    show_crash(report, error)
}

/// The crash window itself, then exit. In the browser "restart osu!" ends the game, which takes the page back to its start.
pub(crate) fn show_crash(report: &str, error: &str) -> ! {
    let res = osm_assets::builtin();
    let builtin: Vec<&Resources> = res.iter().collect();
    let picture = std::fs::read(osm_assets::local::dir().join("osu_crash.png"))
        .ok()
        .and_then(|b| osm_assets::decode_png(&b));
    // port-only: osmium's crash sound plays as the window opens (kept alive while it is up)
    let sound = osm_audio::Engine::start(None, 0.0);
    if let Some(s) = osm_audio::decode_wav(include_bytes!("../../../assets/crash.wav"))
        .filter(|_| osm_render::extras::enabled())
    {
        sound.hits(vec![osm_audio::Hit {
            t: 0.0,
            s: Arc::new(s),
            vol: 1.0,
            pan: 0.0,
            rate: 1.0,
        }])
    }
    match osm_render::crash::show(error, picture, &builtin, || open_url(report)) {
        Ok(osm_render::crash::Choice::Restart) => {
            // already where it runs from (it copied itself there at the first start)
            // shortcut: the Wii U can't start itself again; it goes back to the menu
            #[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
            if let Err(e) = std::process::Command::new(std::env::current_exe().unwrap_or_default())
                .arg("--no-copy")
                .spawn()
            {
                eprintln!("osmium: couldn't restart ({e})")
            }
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

/// The system colour picker (stable's Windows colour dialog): the colour, None when cancelled; Err when there is no picker to run.
#[cfg(windows)]
pub(crate) fn pick_colour() -> Result<Option<[u8; 3]>, ()> {
    #[repr(C)]
    struct ChooseColor {
        size: u32,
        owner: *mut std::ffi::c_void,
        instance: *mut std::ffi::c_void,
        result: u32,
        custom: *mut u32,
        flags: u32,
        data: isize,
        hook: *mut std::ffi::c_void,
        template: *const u16,
    }
    #[link(name = "comdlg32")]
    extern "system" {
        fn ChooseColorW(c: *mut ChooseColor) -> i32;
    }
    let mut custom = [0x00ff_ffffu32; 16];
    let mut c = ChooseColor {
        size: std::mem::size_of::<ChooseColor>() as u32,
        owner: std::ptr::null_mut(),
        instance: std::ptr::null_mut(),
        result: 0,
        custom: custom.as_mut_ptr(),
        flags: 0,
        data: 0,
        hook: std::ptr::null_mut(),
        template: std::ptr::null(),
    };
    // SAFETY: `c` and `custom` outlive the modal call
    Ok((unsafe { ChooseColorW(&mut c) } != 0).then(|| {
        [
            c.result as u8,
            (c.result >> 8) as u8,
            (c.result >> 16) as u8,
        ]
    }))
}

#[cfg(target_os = "macos")]
pub(crate) fn pick_colour() -> Result<Option<[u8; 3]>, ()> {
    // "r, g, b" in 0..65535
    let out = std::process::Command::new("osascript")
        .args(["-e", "choose color"])
        .output()
        .map_err(|_| ())?;
    let v: Vec<u32> = String::from_utf8_lossy(&out.stdout)
        .split(',')
        .filter_map(|x| x.trim().parse().ok())
        .collect();
    Ok((out.status.success() && v.len() == 3)
        .then(|| [(v[0] / 257) as u8, (v[1] / 257) as u8, (v[2] / 257) as u8]))
}

#[cfg(not(any(windows, target_os = "macos", target_os = "wasi")))]
pub(crate) fn pick_colour() -> Result<Option<[u8; 3]>, ()> {
    // zenity answers "rgb(r,g,b)" (or "#rrggbb"), kdialog "#rrggbb"
    use std::process::{Command, Stdio};
    let run =
        |cmd: &str, args: &[&str]| Command::new(cmd).args(args).stderr(Stdio::null()).output();
    // the desktop's portal picks the dialog; the other one only when that isn't installed (a cancel is an answer)
    let tools = if portal_is_kde() {
        [
            ("kdialog", &["--getcolor"][..]),
            ("zenity", &["--color-selection"]),
        ]
    } else {
        [
            ("zenity", &["--color-selection"][..]),
            ("kdialog", &["--getcolor"]),
        ]
    };
    let out = tools
        .iter()
        .find_map(|(cmd, args)| run(cmd, args).ok())
        .ok_or(())?;
    Ok(out
        .status
        .success()
        .then(|| parse_picked_colour(String::from_utf8_lossy(&out.stdout).trim()))
        .flatten())
}

#[cfg(target_os = "wasi")]
pub(crate) fn pick_colour() -> Result<Option<[u8; 3]>, ()> {
    Err(())
}

/// The system's folder picker titled `title`: the folder, None when cancelled; Err when there is no picker to run.
#[cfg(windows)]
pub(crate) fn pick_folder(title: &str) -> Result<Option<std::path::PathBuf>, ()> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::{ffi::c_void, ptr::null_mut};
    #[repr(C)]
    struct BrowseInfo {
        owner: *mut c_void,
        root: *mut c_void,
        display: *mut u16,
        title: *const u16,
        flags: u32,
        callback: *mut c_void,
        param: isize,
        image: i32,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHBrowseForFolderW(b: *mut BrowseInfo) -> *mut c_void;
        fn SHGetPathFromIDListW(id: *const c_void, path: *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> i32;
        fn CoTaskMemFree(p: *mut c_void);
    }
    let title: Vec<u16> = std::ffi::OsStr::new(title)
        .encode_wide()
        .chain([0])
        .collect();
    let (mut name, mut path) = ([0u16; 260], [0u16; 260]);
    // BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE
    let mut b = BrowseInfo {
        owner: null_mut(),
        root: null_mut(),
        display: name.as_mut_ptr(),
        title: title.as_ptr(),
        flags: 0x1 | 0x40,
        callback: null_mut(),
        param: 0,
        image: 0,
    };
    // SAFETY: the buffers outlive the modal call; the item list is freed once read. The dialog needs COM on this (picker) thread.
    unsafe {
        CoInitializeEx(null_mut(), 2);
        let id = SHBrowseForFolderW(&mut b);
        if id.is_null() {
            return Ok(None);
        }
        let ok = SHGetPathFromIDListW(id, path.as_mut_ptr()) != 0;
        CoTaskMemFree(id);
        let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        Ok(ok.then(|| std::ffi::OsString::from_wide(&path[..len]).into()))
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn pick_folder(title: &str) -> Result<Option<std::path::PathBuf>, ()> {
    let script = format!(
        "POSIX path of (choose folder with prompt \"{}\")",
        title.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let out = std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
        .map_err(|_| ())?;
    let p = String::from_utf8_lossy(&out.stdout)
        .trim_end_matches(['\n', '/'])
        .to_string();
    Ok((out.status.success() && !p.is_empty()).then(|| p.into()))
}

#[cfg(not(any(windows, target_os = "macos", target_os = "wasi")))]
pub(crate) fn pick_folder(title: &str) -> Result<Option<std::path::PathBuf>, ()> {
    use std::process::{Command, Stdio};
    let run =
        |cmd: &str, args: &[&str]| Command::new(cmd).args(args).stderr(Stdio::null()).output();
    let zenity = ["--file-selection", "--directory", "--title", title];
    let kdialog = ["--title", title, "--getexistingdirectory"];
    let tools = if portal_is_kde() {
        [("kdialog", &kdialog[..]), ("zenity", &zenity[..])]
    } else {
        [("zenity", &zenity[..]), ("kdialog", &kdialog[..])]
    };
    let out = tools
        .iter()
        .find_map(|(cmd, args)| run(cmd, args).ok())
        .ok_or(())?;
    let p = String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string();
    Ok((out.status.success() && !p.is_empty()).then(|| p.into()))
}

#[cfg(target_os = "wasi")]
pub(crate) fn pick_folder(_title: &str) -> Result<Option<std::path::PathBuf>, ()> {
    Err(())
}

/// The desktop's dialogs come from KDE's portal: the backend xdg-desktop-portal would use for the file chooser (the dialog portal).
/// Its config (portals.conf(5): `<desktop>-portals.conf` for each XDG_CURRENT_DESKTOP entry, then `portals.conf`, in the user, system
/// and data dirs) lists backends; one only counts when its installed `.portal` file implements the file chooser (Hyprland's
/// `default=hyprland;gtk` gets gtk's). With no config, the portals whose `UseIn` names the desktop.
#[cfg(not(any(windows, target_os = "macos", target_os = "wasi")))]
pub(crate) fn portal_is_kde() -> bool {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let home = env("HOME").unwrap_or_default();
    let data: Vec<String> =
        std::iter::once(env("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share")))
            .chain(
                env("XDG_DATA_DIRS")
                    .unwrap_or("/usr/local/share:/usr/share".into())
                    .split(':')
                    .map(String::from),
            )
            .collect();
    let mut dirs = vec![env("XDG_CONFIG_HOME").unwrap_or(format!("{home}/.config"))];
    dirs.extend(
        env("XDG_CONFIG_DIRS")
            .unwrap_or("/etc/xdg".into())
            .split(':')
            .map(String::from),
    );
    dirs.push("/etc".into());
    dirs.extend(data.iter().cloned());
    let desktops: Vec<String> = env("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(String::from)
        .collect();
    let names: Vec<String> = desktops
        .iter()
        .map(|d| format!("{}-portals.conf", d.to_lowercase()))
        .chain(["portals.conf".to_string()])
        .collect();
    let conf = dirs
        .iter()
        .flat_map(|d| {
            names
                .iter()
                .map(move |n| format!("{d}/xdg-desktop-portal/{n}"))
        })
        .find_map(|f| std::fs::read_to_string(f).ok());
    let portals: Vec<(String, String)> = data
        .iter()
        .filter_map(|d| std::fs::read_dir(format!("{d}/xdg-desktop-portal/portals")).ok())
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            Some((
                p.file_stem()?.to_str()?.to_string(),
                std::fs::read_to_string(&p).ok()?,
            ))
        })
        .collect();
    chooser_backend(conf.as_deref(), &portals, &desktops).as_deref() == Some("kde")
}

/// The file chooser's backend: the config's `org.freedesktop.impl.portal.FileChooser` list in [preferred] (else its `default`), first
/// installed portal (name, `.portal` text) implementing the file chooser; `none` → none; `*` or no config → the first such portal whose
/// `UseIn` names one of `desktops`.
#[cfg_attr(
    any(windows, target_os = "macos", target_os = "wasi"),
    allow(dead_code)
)]
pub(crate) fn chooser_backend(
    conf: Option<&str>,
    portals: &[(String, String)],
    desktops: &[String],
) -> Option<String> {
    const CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
    fn key<'a>(text: &'a str, k: &str) -> &'a str {
        text.lines()
            .find_map(|l| {
                l.trim()
                    .strip_prefix(k)?
                    .trim_start()
                    .strip_prefix('=')
                    .map(str::trim)
            })
            .unwrap_or("")
    }
    let chooses = |name: &str| {
        portals
            .iter()
            .any(|(n, t)| n == name && key(t, "Interfaces").split(';').any(|i| i.trim() == CHOOSER))
    };
    let by_desktop = || {
        portals
            .iter()
            .find(|(n, t)| {
                chooses(n)
                    && key(t, "UseIn")
                        .split(';')
                        .any(|u| desktops.iter().any(|d| d.eq_ignore_ascii_case(u.trim())))
            })
            .map(|p| p.0.clone())
    };
    let Some(conf) = conf else {
        return by_desktop();
    };
    let mut section = "";
    let (mut default, mut chooser) = (None, None);
    for line in conf
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = s;
            continue;
        }
        let Some((k, v)) = line.split_once('=').filter(|_| section == "preferred") else {
            continue;
        };
        match k.trim() {
            "default" => default = Some(v),
            CHOOSER => chooser = Some(v),
            _ => {}
        }
    }
    for name in chooser
        .or(default)
        .unwrap_or("")
        .split(';')
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        match name {
            "none" => return None,
            "*" => return by_desktop(),
            n if chooses(n) => return Some(n.to_string()),
            _ => {}
        }
    }
    None
}

/// A colour picker's answer: "rgb(r,g,b)" / "rgba(r,g,b,a)" or "#rrggbb" (also 16-bit "#rrrrggggbbbb").
#[cfg_attr(
    any(windows, target_os = "macos", target_os = "wasi"),
    allow(dead_code)
)]
pub(crate) fn parse_picked_colour(s: &str) -> Option<[u8; 3]> {
    if let Some(hex) = s.strip_prefix('#') {
        let n = hex.len() / 3;
        if !(n == 2 || n == 4) || hex.len() % 3 != 0 {
            return None;
        }
        let c = |i: usize| u8::from_str_radix(&hex[i * n..i * n + 2], 16).ok();
        return Some([c(0)?, c(1)?, c(2)?]);
    }
    let inner = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let v: Vec<u8> = inner
        .split(',')
        .take(3)
        .filter_map(|x| x.trim().parse().ok())
        .collect();
    (v.len() == 3).then(|| [v[0], v[1], v[2]])
}

/// DetectPerformanceIssues (`BackgroundAppDetector`): while allowed (the option on, not playing; shared flag) the process list is checked
/// every 5 minutes for apps known to hurt performance (f.lux, process "flux"); each is reported once on the channel, then the scan ends.
pub(crate) fn start_perf_scan(on: bool) -> (Arc<AtomicBool>, mpsc::Receiver<&'static str>) {
    let allowed = Arc::new(AtomicBool::new(on));
    let (tx, rx) = mpsc::channel();
    let a = allowed.clone();
    std::thread::spawn(move || loop {
        if !a.load(Relaxed) {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        if process_names().iter().any(|n| n == "flux") {
            let _ = tx.send("f.lux");
            return;
        }
        std::thread::sleep(Duration::from_secs(300));
    });
    (allowed, rx)
}

/// Running processes' names (as .NET's `Process.ProcessName`: the executable without its extension).
pub(crate) fn process_names() -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
            .map(|n| n.trim_end().to_string())
            .collect()
    }
    #[cfg(windows)]
    {
        let out = osm_assets::command("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        out.lines()
            .filter_map(|l| l.split('"').nth(1))
            .map(|n| {
                n.strip_suffix(".exe")
                    .or_else(|| n.strip_suffix(".EXE"))
                    .unwrap_or(n)
                    .to_string()
            })
            .collect()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let out = osm_assets::command("ps")
            .args(["-axco", "comm"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        out.lines().skip(1).map(|l| l.trim().to_string()).collect()
    }
}

/// `GameBase.OpenFolder`: the folder in the file manager.
pub(crate) fn open_folder(dir: &Path) {
    open_url(&dir.to_string_lossy())
}

/// The folder and everything in it made writable for you (stable's elevated helper clears read-only flags; its access rules for
/// every user are Windows-only).
pub(crate) fn allow_user_writes(dir: &Path) {
    let Ok(m) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if m.file_type().is_symlink() {
        return;
    }
    let mut p = m.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.set_mode(p.mode() | if m.is_dir() { 0o700 } else { 0o600 })
    }
    #[cfg(not(unix))]
    {
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false)
    }
    let _ = std::fs::set_permissions(dir, p);
    if m.is_dir() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            allow_user_writes(&e.path())
        }
    }
}

/// An http(s) URL opens in the default browser
/// Opens a text file in the system's text editor: `.osu`/`.osb` are often associated with osu! itself, so not their own handler.
pub(crate) fn open_text(path: &str) {
    let cmd = if cfg!(windows) {
        Some(osm_assets::command("notepad.exe"))
    } else if cfg!(target_os = "macos") {
        let mut c = osm_assets::command("open");
        c.arg("-t");
        Some(c)
    } else if cfg!(any(target_os = "wasi", target_os = "android")) {
        None
    } else {
        // the text/plain default (freedesktop), launched through gtk-launch
        std::process::Command::new("xdg-mime")
            .args(["query", "default", "text/plain"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|d| !d.is_empty())
            .map(|d| {
                let mut c = osm_assets::command("gtk-launch");
                c.arg(d);
                c
            })
    };
    let Some(mut c) = cmd else {
        return open_url(path);
    };
    c.arg(path);
    let path = path.to_owned();
    std::thread::spawn(move || {
        if !c.status().is_ok_and(|s| s.success()) {
            open_url(&path)
        }
    });
}

pub(crate) fn open_url(url: &str) {
    #[cfg(target_os = "wasi")]
    return osm_render::web::open_url(url);
    #[allow(unreachable_code)]
    // shortcut: Android through the activity manager's command line, not an Intent from the activity over JNI
    let (cmd, args): (&str, &[&str]) = if cfg!(windows) {
        ("cmd", &["/C", "start", ""])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(target_os = "android") {
        (
            "/system/bin/am",
            &["start", "-a", "android.intent.action.VIEW", "-d"],
        )
    } else {
        ("xdg-open", &[])
    };
    let mut c = osm_assets::command(cmd);
    c.args(args).arg(url);
    std::thread::spawn(move || {
        let _ = c.status();
    });
}
