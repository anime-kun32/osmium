//! Bakes the game's assets into the build: an osu!(stable) install (`OSU_INSTALL` if set, else `install()` scans the usual places) gives `osu!gameplay.dll` / `osu!ui.dll`
//! (included as-is by `embedded`) and the English table, which the game's own code reads out of `osu!.exe` via the .NET helper
//! `tools/osmium-locdump` (needs a .NET 8+ SDK: `DOTNET`, else the repo's `tools/dotnet/dotnet`, else `dotnet`), which also reads the
//! game's build version (`version.rs`: `GAME_VERSION`, `GAME_BUILD`), so nothing in the code names a game version.
use std::{env, path::{Path, PathBuf}, process::Command};

fn is_install(p: &Path) -> bool { ["osu!.exe", "osu!ui.dll", "osu!gameplay.dll"].iter().all(|f| p.join(f).is_file()) }

/// Default install places on the build machine, in order: the repo's `osu!(stable)/` (dev copy), then per OS
/// Windows `%LOCALAPPDATA%\osu!` (the installer's default) and Program Files; Linux osu-winello and Wine prefixes; macOS the osu!.app wrapper.
fn candidates() -> Vec<PathBuf> {
    let var = |k: &str| env::var_os(k).map(PathBuf::from);
    let home = var("HOME").or_else(|| var("USERPROFILE"));
    let mut c = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)")];
    // inside a Wine prefix: the installer's per-user default (any user name), or a root install
    let wine = |c: &mut Vec<PathBuf>, prefix: PathBuf| {
        let dc = prefix.join("drive_c");
        for u in std::fs::read_dir(dc.join("users")).into_iter().flatten().flatten() {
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

fn main() {
    println!("cargo:rerun-if-env-changed=OSU_INSTALL");
    println!("cargo:rerun-if-env-changed=DOTNET");
    println!("cargo:rerun-if-env-changed=WINEPREFIX");
    let inst = match env::var_os("OSU_INSTALL") {
        Some(p) => PathBuf::from(p),
        None => { let c = candidates(); c.iter().find(|p| is_install(p)).cloned().unwrap_or_else(|| panic!("no osu!(stable) install found; set OSU_INSTALL to the folder with osu!.exe. Looked in:\n{}", c.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"))) }
    };
    let inst = inst.canonicalize().unwrap_or_else(|e| panic!("osu! install {}: {e}", inst.display()));
    println!("cargo:warning=baking osu! assets from {}", inst.display());
    for (var, f) in [("OSM_GAMEPLAY_DLL", "osu!gameplay.dll"), ("OSM_UI_DLL", "osu!ui.dll"), ("", "osu!.exe")] {
        let p = inst.join(f);
        assert!(p.is_file(), "{} not found", p.display());
        println!("cargo:rerun-if-changed={}", p.display());
        if !var.is_empty() { println!("cargo:rustc-env={var}={}", p.display()) }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let proj = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/osmium-locdump");
    println!("cargo:rerun-if-changed={}", proj.display());
    let repo_sdk = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/dotnet/dotnet");
    let dotnet = env::var_os("DOTNET").unwrap_or(if repo_sdk.is_file() { repo_sdk.into() } else { "dotnet".into() });
    let ok = |c: &mut Command| c.status().is_ok_and(|s| s.success());
    assert!(ok(Command::new(&dotnet).args(["build", "-c", "Release", "--nologo", "-v", "q", "-o"]).arg(out.join("locdump")).arg(&proj)), "building tools/osmium-locdump failed (needs a .NET 8+ SDK)");
    assert!(ok(Command::new(&dotnet).arg(out.join("locdump/osmium-locdump.dll")).arg(inst.join("osu!.exe")).arg(out.join("en.txt")).arg(out.join("version.txt"))), "osmium-locdump couldn't read the English table / build version from osu!.exe");
    let ver = std::fs::read_to_string(out.join("version.txt")).unwrap();
    let (version, build) = ver.split_once('\n').expect("version.txt: version, build");
    let build: i32 = build.trim().parse().expect("version.txt: build number");
    std::fs::write(out.join("version.rs"), format!("/// The baked install's build as stable shows it after \"b\"\npub const GAME_VERSION: &str = {version:?};\n/// Its build number: the version stable writes into its databases\npub const GAME_BUILD: i32 = {build};\n")).unwrap();
}
