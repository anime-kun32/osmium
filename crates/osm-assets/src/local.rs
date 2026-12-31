//! The game files osmium needs from the user's own osu!(stable) install, copied into an `assets` folder next to the binary on the first
//! launch and again whenever the install's files change: `osu!gameplay.dll` / `osu!ui.dll` as they are, plus the English table, the
//! game's build and the pictures of the crash window (`osu_crash.png`) and the editor's dialogs read out of `osu!.exe` by the embedded helper `locdump` (written out next to them and run there), which runs the
//! game's own code (on Windows with the .NET Framework 4 that osu! uses, elsewhere with the .NET inside the helper; on Android the helper is packed in the app, see `android/locdump.c`). Nothing from the game is in the binary itself.
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        OnceLock,
    },
    time::UNIX_EPOCH,
};

pub const FILES: [&str; 3] = ["osu!.exe", "osu!ui.dll", "osu!gameplay.dll"];
/// What a complete `assets` folder holds.
const MADE: [&str; 4] = ["osu!gameplay.dll", "osu!ui.dll", "en.txt", "version.txt"];
/// The install the folder was made from, with each file's size and modification time.
const SOURCE: &str = "source.txt";

pub fn is_install(p: &Path) -> bool {
    FILES.iter().all(|f| p.join(f).is_file())
}

/// Where an install usually is, in order: an `osu!(stable)` folder in the working directory or one of its parents, then per OS
/// Windows `%LOCALAPPDATA%\osu!` (the installer's default) and Program Files; Linux osu-winello and Wine prefixes; macOS the osu!.app wrapper.
fn candidates() -> Vec<PathBuf> {
    // a phone has no install, only what osmium downloaded
    if cfg!(target_os = "android") {
        return vec![];
    }
    let var = |k: &str| env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = var("HOME").or_else(|| var("USERPROFILE"));
    let mut c: Vec<PathBuf> = env::current_dir()
        .map(|d| d.ancestors().map(|a| a.join("osu!(stable)")).collect())
        .unwrap_or_default();
    // inside a Wine prefix: the installer's per-user default (any user name), or a root install
    let wine = |c: &mut Vec<PathBuf>, prefix: PathBuf| {
        let dc = prefix.join("drive_c");
        for u in fs::read_dir(dc.join("users"))
            .into_iter()
            .flatten()
            .flatten()
        {
            c.extend([
                u.path().join("AppData/Local/osu!"),
                u.path().join("Local Settings/Application Data/osu!"),
            ]);
        }
        c.extend([
            dc.join("osu!"),
            dc.join("Program Files (x86)/osu!"),
            dc.join("Program Files/osu!"),
        ]);
    };
    if cfg!(windows) {
        c.extend(
            ["LOCALAPPDATA", "ProgramFiles(x86)", "ProgramFiles"]
                .iter()
                .filter_map(|k| var(k))
                .map(|d| d.join("osu!")),
        );
    } else if cfg!(target_os = "macos") {
        for apps in [
            Some(PathBuf::from("/Applications")),
            home.as_ref().map(|h| h.join("Applications")),
        ]
        .into_iter()
        .flatten()
        {
            for p in ["Contents/Resources", "Contents/SharedSupport/prefix"] {
                wine(&mut c, apps.join("osu!.app").join(p))
            }
        }
        if let Some(h) = &home {
            wine(&mut c, var("WINEPREFIX").unwrap_or(h.join(".wine")))
        }
    } else if let Some(h) = &home {
        let share = var("XDG_DATA_HOME").unwrap_or(h.join(".local/share"));
        c.extend([share.join("osu-wine/osu!"), share.join("osu-wine/OSU")]);
        wine(&mut c, share.join("wineprefixes/osu-wineprefix"));
        wine(&mut c, var("WINEPREFIX").unwrap_or(h.join(".wine")));
    }
    c
}

/// `OSU_PATH` if set, else the first install among `candidates`.
pub fn find_install() -> Result<PathBuf, String> {
    if let Some(p) = crate::env_var("OSU_PATH").map(PathBuf::from) {
        return if is_install(&p) {
            Ok(p)
        } else {
            Err(format!(
                "OSU_PATH={} has no {}",
                p.display(),
                FILES.join(" / ")
            ))
        };
    }
    let c = candidates();
    c.iter().find(|p| is_install(p)).cloned().ok_or_else(|| format!("no osu!(stable) install found; set OSU_PATH to the folder with osu!.exe. Looked in:\n{}",
        c.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")))
}

/// Where osmium keeps the game files it downloaded itself (beside the binary, like `assets`).
pub fn downloaded() -> PathBuf {
    base().join("osu!(stable)")
}

/// The folder the game files are read from: the user's install, else the files osmium downloaded.
pub fn game_files() -> Result<PathBuf, String> {
    find_install().or_else(|e| Some(downloaded()).filter(|d| is_install(d)).ok_or(e))
}

/// Nothing to make the `assets` folder from and none made yet: no install (and no `OSU_PATH` naming one), no downloaded files.
pub fn missing() -> bool {
    let assets = base().join("assets");
    crate::env_var("OSU_PATH").is_none()
        && game_files().is_err()
        && !MADE.iter().all(|f| assets.join(f).is_file())
}

/// The Wii U's app folder on the SD card (`sd:/wiiu/apps/osmium`): the game, its `assets` and its data are all there.
pub fn app_dir() -> PathBuf {
    PathBuf::from("/vol/external01/wiiu/apps/osmium")
}

/// The binary's folder (a test or example binary's: the profile folder above `deps` / `examples`; the Wii U's app folder).
pub(crate) fn base() -> PathBuf {
    if cfg!(target_os = "cafe") {
        return app_dir();
    }
    // Android: the app's data folder (the app's entry point makes it the working directory; the binary is the system's app_process)
    if cfg!(target_os = "android") {
        return env::current_dir().unwrap_or_default();
    }
    let exe = env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    // an AppImage is read-only and mounted somewhere new each run: the per-user folder a plain osmium copies itself to
    if appimage() {
        let var = |k| env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        if let Some(d) =
            var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))
        {
            return d.join("osmium");
        }
    }
    if dir
        .file_name()
        .is_some_and(|n| n == "deps" || n == "examples")
    {
        dir.parent().unwrap_or(&dir).to_path_buf()
    } else {
        dir
    }
}

/// Running from an AppImage (its `AppRun` sets `APPDIR`, the folder the binary is in).
pub(crate) fn appimage() -> bool {
    cfg!(target_os = "linux")
        && env::var_os("APPDIR")
            .is_some_and(|a| !a.is_empty() && env::current_exe().is_ok_and(|e| e.starts_with(a)))
}

fn source(inst: &Path) -> Result<String, String> {
    let mut s = format!("{}\n", inst.display());
    for f in FILES {
        let m =
            fs::metadata(inst.join(f)).map_err(|e| format!("{}: {e}", inst.join(f).display()))?;
        let t = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        s += &format!("{f} {} {t}\n", m.len());
    }
    // what the folder holds changed (the crash window's and the editor dialogs' pictures): older folders are made again
    s += "contents 3\n";
    Ok(s)
}

/// Make `dir` from `inst` (built aside, then swapped in, so a failed run leaves the old folder as it was).
fn make(inst: &Path, dir: &Path, src: &str) -> Result<(), String> {
    let tmp = dir.with_extension("new");
    let _ = fs::remove_dir_all(&tmp);
    let made = fill(inst, &tmp, src);
    if made.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    made?;
    let _ = fs::remove_dir_all(dir);
    fs::rename(&tmp, dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// The helper, built by `build.rs`: on Windows a .NET Framework 4 exe, elsewhere (gzipped) one file with the .NET it needs inside.
#[cfg(all(locdump, windows))]
const HELPER: Option<(&str, &[u8])> = Some((
    "locdump.exe",
    include_bytes!(concat!(env!("OUT_DIR"), "/locdump/locdump.exe")),
));
#[cfg(all(locdump, not(windows)))]
const HELPER: Option<(&str, &[u8])> = Some((
    "osmium-locdump",
    include_bytes!(concat!(env!("OUT_DIR"), "/locdump/locdump.gz")),
));
#[cfg(not(any(locdump, target_os = "android")))]
const HELPER: Option<(&str, &[u8])> = None;

/// Android: the helper in the app's library folder (beside this library), the only place an app may run programs from.
#[cfg(target_os = "android")]
fn write_helper(_: &Path) -> Result<PathBuf, String> {
    let mut info = unsafe { std::mem::zeroed::<libc::Dl_info>() };
    let found = unsafe { libc::dladdr(write_helper as *const libc::c_void, &mut info) };
    if found == 0 || info.dli_fname.is_null() {
        return Err("the app's library folder wasn't found".into());
    }
    let lib = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_string_lossy();
    Ok(Path::new(&*lib).with_file_name("liblocdump.so"))
}

/// Write the helper into `dir`, ready to run.
#[cfg(not(target_os = "android"))]
fn write_helper(dir: &Path) -> Result<PathBuf, String> {
    let Some((name, data)) = HELPER else {
        return Err("this osmium was built without locdump (no .NET SDK at build time)".into());
    };
    let path = dir.join(name);
    use std::io::{self, Write};
    let write = || -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut f = fs::File::create(&path)?;
        if cfg!(windows) {
            return f.write_all(data);
        }
        io::copy(&mut flate2::read::GzDecoder::new(data), &mut f)?;
        #[cfg(unix)]
        f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        Ok(())
    };
    write().map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

fn fill(inst: &Path, tmp: &Path, src: &str) -> Result<(), String> {
    fs::create_dir_all(tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let hdir = tmp.join("locdump");
    let helper = write_helper(&hdir)?;
    for f in ["osu!gameplay.dll", "osu!ui.dll"] {
        fs::copy(inst.join(f), tmp.join(f)).map_err(|e| format!("copying {f}: {e}"))?;
    }
    let ok = crate::command(&helper)
        .arg(inst.join("osu!.exe"))
        .arg(tmp.join("en.txt"))
        .arg(tmp.join("version.txt"))
        .status();
    match ok {
        Ok(s) if s.success() => {}
        Ok(s) => return Err(format!("locdump couldn't read osu!.exe ({s})")),
        Err(e) if cfg!(windows) => {
            return Err(format!(
                "can't run locdump ({e}); it needs the .NET Framework 4 osu! uses"
            ))
        }
        Err(e) => return Err(format!("can't run {} ({e})", helper.display())),
    }
    let _ = fs::remove_dir_all(&hdir);
    fs::write(tmp.join(SOURCE), src).map_err(|e| e.to_string())
}

static REGEN: AtomicBool = AtomicBool::new(false);

/// Make `prepare` rebuild the `assets` folder even when it is up to date (call before anything reads the game files).
pub fn regenerate() {
    REGEN.store(true, Relaxed)
}

/// The `assets` folder, made or refreshed from the install first if needed (once per run). Without an install an existing folder is used as is.
pub fn prepare() -> Result<&'static Path, &'static str> {
    static DIR: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = base().join("assets");
        let complete = |d: &Path| MADE.iter().all(|f| d.join(f).is_file());
        let regen = REGEN.load(Relaxed);
        // the browser build's folder comes made with the page (web/build.sh) or, like the Wii U's, is copied from a desktop osmium (which made it
        // from the user's install): their installs are never looked at
        let install = if cfg!(target_os = "wasi") { Err("no game files: copy the assets folder from beside a desktop osmium into the page's folder, or rebuild it with web/build.sh".to_string()) }
            else if cfg!(target_os = "cafe") { Err("no game files: copy the assets folder from beside a desktop osmium to sd:/wiiu/apps/osmium/assets".to_string()) }
            else { game_files() };
        match install {
            Ok(inst) => {
                let src = source(&inst)?;
                if regen || !complete(&dir) || fs::read_to_string(dir.join(SOURCE)).ok().as_deref() != Some(&src) {
                    eprintln!("osmium: copying the game files from {} to {}", inst.display(), dir.display());
                    make(&inst, &dir, &src)?;
                }
            }
            Err(e) if regen || !complete(&dir) => return Err(e),
            Err(_) => {}
        }
        Ok(dir)
    }).as_ref().map(PathBuf::as_path).map_err(String::as_str)
}

/// `prepare`, for code that can't go on without the game files.
pub fn dir() -> &'static Path {
    prepare().unwrap_or_else(|e| panic!("osmium's game files: {e}"))
}

/// A file of the `assets` folder.
pub fn read(name: &str) -> Vec<u8> {
    let p = dir().join(name);
    fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The game's build as stable shows it after "b", and its build number (the version stable writes into its databases).
fn version() -> &'static (String, i32) {
    static V: OnceLock<(String, i32)> = OnceLock::new();
    V.get_or_init(|| {
        let text = String::from_utf8_lossy(&read("version.txt")).into_owned();
        let (v, b) = text.split_once('\n').expect("version.txt: version, build");
        (
            v.to_string(),
            b.trim().parse().expect("version.txt: build number"),
        )
    })
}
pub fn game_version() -> &'static str {
    &version().0
}
pub fn game_build() -> i32 {
    version().1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(locdump, not(windows)))]
    #[test]
    fn helper_runs_without_an_installed_dotnet() {
        let d = env::temp_dir().join(format!("osm-locdump-{}", std::process::id()));
        // no arguments: its own code runs and fails on the first one
        let ran = std::process::Command::new(write_helper(&d).unwrap())
            .env_clear()
            .output()
            .unwrap();
        fs::remove_dir_all(&d).unwrap();
        let err = String::from_utf8_lossy(&ran.stderr);
        assert!(err.contains("IndexOutOfRangeException"), "{err}");
    }

    #[test]
    fn source_changes_with_the_install() {
        let d = env::temp_dir().join(format!("osm-local-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        for f in FILES {
            fs::write(d.join(f), b"x").unwrap()
        }
        assert!(is_install(&d));
        let a = source(&d).unwrap();
        fs::write(d.join("osu!.exe"), b"xy").unwrap();
        assert_ne!(a, source(&d).unwrap());
        fs::remove_dir_all(&d).unwrap();
    }
}
