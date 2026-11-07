//! The game files osmium needs from the user's own osu!(stable) install, copied into an `assets` folder next to the binary on the first
//! launch and again whenever the install's files change: `osu!gameplay.dll` / `osu!ui.dll` as they are, plus the English table and the
//! game's build read out of `osu!.exe` by the embedded helper `locdump` (written out next to them and run there), which runs the
//! game's own code (on Windows with the .NET Framework 4 that osu! uses, elsewhere a .NET 8+ runtime: `DOTNET`, else `dotnet`). Nothing from the game is in the binary itself.
use std::{env, fs, path::{Path, PathBuf}, sync::{atomic::{AtomicBool, Ordering::Relaxed}, OnceLock}, time::UNIX_EPOCH};

const FILES: [&str; 3] = ["osu!.exe", "osu!ui.dll", "osu!gameplay.dll"];
/// What a complete `assets` folder holds.
const MADE: [&str; 4] = ["osu!gameplay.dll", "osu!ui.dll", "en.txt", "version.txt"];
/// The install the folder was made from, with each file's size and modification time.
const SOURCE: &str = "source.txt";

pub fn is_install(p: &Path) -> bool { FILES.iter().all(|f| p.join(f).is_file()) }

/// Where an install usually is, in order: an `osu!(stable)` folder in the working directory or one of its parents, then per OS
/// Windows `%LOCALAPPDATA%\osu!` (the installer's default) and Program Files; Linux osu-winello and Wine prefixes; macOS the osu!.app wrapper.
fn candidates() -> Vec<PathBuf> {
    let var = |k: &str| env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = var("HOME").or_else(|| var("USERPROFILE"));
    let mut c: Vec<PathBuf> = env::current_dir().map(|d| d.ancestors().map(|a| a.join("osu!(stable)")).collect()).unwrap_or_default();
    // inside a Wine prefix: the installer's per-user default (any user name), or a root install
    let wine = |c: &mut Vec<PathBuf>, prefix: PathBuf| {
        let dc = prefix.join("drive_c");
        for u in fs::read_dir(dc.join("users")).into_iter().flatten().flatten() {
            c.extend([u.path().join("AppData/Local/osu!"), u.path().join("Local Settings/Application Data/osu!")]);
        }
        c.extend([dc.join("osu!"), dc.join("Program Files (x86)/osu!"), dc.join("Program Files/osu!")]);
    };
    if cfg!(windows) {
        c.extend(["LOCALAPPDATA", "ProgramFiles(x86)", "ProgramFiles"].iter().filter_map(|k| var(k)).map(|d| d.join("osu!")));
    } else if cfg!(target_os = "macos") {
        for apps in [Some(PathBuf::from("/Applications")), home.as_ref().map(|h| h.join("Applications"))].into_iter().flatten() {
            for p in ["Contents/Resources", "Contents/SharedSupport/prefix"] { wine(&mut c, apps.join("osu!.app").join(p)) }
        }
        if let Some(h) = &home { wine(&mut c, var("WINEPREFIX").unwrap_or(h.join(".wine"))) }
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
    if let Some(p) = env::var_os("OSU_PATH").filter(|v| !v.is_empty()).map(PathBuf::from) {
        return if is_install(&p) { Ok(p) } else { Err(format!("OSU_PATH={} has no {}", p.display(), FILES.join(" / "))) }
    }
    let c = candidates();
    c.iter().find(|p| is_install(p)).cloned().ok_or_else(|| format!("no osu!(stable) install found; set OSU_PATH to the folder with osu!.exe. Looked in:\n{}",
        c.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")))
}

/// The binary's folder (a test or example binary's: the profile folder above `deps` / `examples`).
fn base() -> PathBuf {
    let exe = env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    if dir.file_name().is_some_and(|n| n == "deps" || n == "examples") { dir.parent().unwrap_or(&dir).to_path_buf() } else { dir }
}

fn source(inst: &Path) -> Result<String, String> {
    let mut s = format!("{}\n", inst.display());
    for f in FILES {
        let m = fs::metadata(inst.join(f)).map_err(|e| format!("{}: {e}", inst.join(f).display()))?;
        let t = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        s += &format!("{f} {} {t}\n", m.len());
    }
    Ok(s)
}

/// Make `dir` from `inst` (built aside, then swapped in, so a failed run leaves the old folder as it was).
fn make(inst: &Path, dir: &Path, src: &str) -> Result<(), String> {
    let tmp = dir.with_extension("new");
    let _ = fs::remove_dir_all(&tmp);
    let made = fill(inst, &tmp, src);
    if made.is_err() { let _ = fs::remove_dir_all(&tmp); }
    made?;
    let _ = fs::remove_dir_all(dir);
    fs::rename(&tmp, dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// The helper's files, built by `build.rs`: on Windows a .NET Framework 4 exe, elsewhere a framework-dependent .NET app (its code and its runtime config).
#[cfg(all(locdump, windows))]
const HELPER: [(&str, &[u8]); 1] = [("locdump.exe", include_bytes!(concat!(env!("OUT_DIR"), "/locdump/locdump.exe")))];
#[cfg(all(locdump, not(windows)))]
const HELPER: [(&str, &[u8]); 2] = [
    ("locdump.dll", include_bytes!(concat!(env!("OUT_DIR"), "/locdump/locdump.dll"))),
    ("locdump.runtimeconfig.json", include_bytes!(concat!(env!("OUT_DIR"), "/locdump/locdump.runtimeconfig.json"))),
];
#[cfg(all(not(locdump), not(target_os = "wasi")))]
const HELPER: [(&str, &[u8]); 0] = [];

/// The browser build: the page runs the helper (built for .NET's WebAssembly runtime) on the files of its storage.
#[cfg(target_os = "wasi")]
fn fill(inst: &Path, tmp: &Path, src: &str) -> Result<(), String> {
    #[link(wasm_import_module = "osm")]
    extern "C" {
        /// locdump <exe> <en.txt> <version.txt>, paths in the module's storage; 0 = done, else an error message's length in `err`
        fn locdump(exe: *const u8, exe_len: usize, en: *const u8, en_len: usize, version: *const u8, version_len: usize, err: *mut u8, err_cap: usize) -> usize;
    }
    fs::create_dir_all(tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    for f in ["osu!gameplay.dll", "osu!ui.dll"] { fs::copy(inst.join(f), tmp.join(f)).map_err(|e| format!("copying {f}: {e}"))?; }
    let [exe, en, version] = [inst.join("osu!.exe"), tmp.join("en.txt"), tmp.join("version.txt")].map(|p| p.to_string_lossy().into_owned());
    let mut err = vec![0u8; 1024];
    let n = unsafe { locdump(exe.as_ptr(), exe.len(), en.as_ptr(), en.len(), version.as_ptr(), version.len(), err.as_mut_ptr(), err.len()) };
    if n != 0 { return Err(format!("locdump couldn't read osu!.exe ({})", String::from_utf8_lossy(&err[..n.min(err.len())]))) }
    fs::write(tmp.join(SOURCE), src).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "wasi"))]
fn fill(inst: &Path, tmp: &Path, src: &str) -> Result<(), String> {
    if HELPER.is_empty() { return Err("this osmium was built without locdump (no .NET SDK at build time)".into()) }
    let hdir = tmp.join("locdump");
    fs::create_dir_all(&hdir).map_err(|e| format!("{}: {e}", hdir.display()))?;
    for (f, b) in HELPER { fs::write(hdir.join(f), b).map_err(|e| format!("{}: {e}", hdir.join(f).display()))?; }
    let helper = hdir.join(HELPER[0].0);
    for f in ["osu!gameplay.dll", "osu!ui.dll"] { fs::copy(inst.join(f), tmp.join(f)).map_err(|e| format!("copying {f}: {e}"))?; }
    let dotnet = env::var_os("DOTNET").unwrap_or("dotnet".into());
    let mut cmd = if cfg!(windows) { crate::command(&helper) } else { let mut c = crate::command(&dotnet); c.arg(&helper); c };
    let ok = cmd.arg(inst.join("osu!.exe")).arg(tmp.join("en.txt")).arg(tmp.join("version.txt")).status();
    match ok {
        Ok(s) if s.success() => {}
        Ok(s) => return Err(format!("locdump couldn't read osu!.exe ({s})")),
        Err(e) if cfg!(windows) => return Err(format!("can't run locdump ({e}); it needs the .NET Framework 4 osu! uses")),
        Err(e) => return Err(format!("can't run {} ({e}); osmium needs a .NET 8 or newer runtime once to read osu!.exe", Path::new(&dotnet).display())),
    }
    let _ = fs::remove_dir_all(&hdir);
    fs::write(tmp.join(SOURCE), src).map_err(|e| e.to_string())
}

static REGEN: AtomicBool = AtomicBool::new(false);

/// Make `prepare` rebuild the `assets` folder even when it is up to date (call before anything reads the game files).
pub fn regenerate() { REGEN.store(true, Relaxed) }

/// The `assets` folder, made or refreshed from the install first if needed (once per run). Without an install an existing folder is used as is.
pub fn prepare() -> Result<&'static Path, &'static str> {
    static DIR: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = base().join("assets");
        let complete = |d: &Path| MADE.iter().all(|f| d.join(f).is_file());
        let regen = REGEN.load(Relaxed);
        match find_install() {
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
pub fn dir() -> &'static Path { prepare().unwrap_or_else(|e| panic!("osmium's game files: {e}")) }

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
        (v.to_string(), b.trim().parse().expect("version.txt: build number"))
    })
}
pub fn game_version() -> &'static str { &version().0 }
pub fn game_build() -> i32 { version().1 }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_changes_with_the_install() {
        let d = env::temp_dir().join(format!("osm-local-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        for f in FILES { fs::write(d.join(f), b"x").unwrap() }
        assert!(is_install(&d));
        let a = source(&d).unwrap();
        fs::write(d.join("osu!.exe"), b"xy").unwrap();
        assert_ne!(a, source(&d).unwrap());
        fs::remove_dir_all(&d).unwrap();
    }
}
