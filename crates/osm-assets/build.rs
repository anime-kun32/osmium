//! Bakes the game's assets into the build: `OSU_INSTALL` (an osu!stable install, required) gives `osu!gameplay.dll` / `osu!ui.dll`
//! (included as-is by `embedded`) and the English table, which the game's own code reads out of `osu!.exe` via the .NET helper
//! `tools/osmium-locdump` (needs a .NET 8+ SDK: `dotnet`, or the one named by `DOTNET`).
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=OSU_INSTALL");
    println!("cargo:rerun-if-env-changed=DOTNET");
    let inst = PathBuf::from(env::var_os("OSU_INSTALL").expect("set OSU_INSTALL to your osu!stable install folder (the one with osu!.exe)"));
    let inst = inst.canonicalize().unwrap_or_else(|e| panic!("OSU_INSTALL {}: {e}", inst.display()));
    for (var, f) in [("OSM_GAMEPLAY_DLL", "osu!gameplay.dll"), ("OSM_UI_DLL", "osu!ui.dll"), ("", "osu!.exe")] {
        let p = inst.join(f);
        assert!(p.is_file(), "{} not found", p.display());
        println!("cargo:rerun-if-changed={}", p.display());
        if !var.is_empty() { println!("cargo:rustc-env={var}={}", p.display()) }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let proj = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/osmium-locdump");
    println!("cargo:rerun-if-changed={}", proj.display());
    let dotnet = env::var_os("DOTNET").unwrap_or("dotnet".into());
    let ok = |c: &mut Command| c.status().is_ok_and(|s| s.success());
    assert!(ok(Command::new(&dotnet).args(["build", "-c", "Release", "--nologo", "-v", "q", "-o"]).arg(out.join("locdump")).arg(&proj)), "building tools/osmium-locdump failed (needs a .NET 8+ SDK)");
    assert!(ok(Command::new(&dotnet).arg(out.join("locdump/osmium-locdump.dll")).arg(inst.join("osu!.exe")).arg(out.join("en.txt"))), "osmium-locdump couldn't read the English table from osu!.exe");
}
