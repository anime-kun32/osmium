//! Builds the .NET helper `tools/locdump`, which the binary embeds and runs to read the English table and build version out of
//! the user's `osu!.exe` (see `src/local.rs`); for Windows targets as a .NET Framework 4 exe. Needs a .NET 8+ SDK: `DOTNET`, else the repo's `tools/dotnet/dotnet`, else `dotnet`; without
//! one the build still succeeds, but the game can then only use an existing `assets` folder. No game files are read here.
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=DOTNET");
    println!("cargo::rustc-check-cfg=cfg(locdump)");
    // the browser build runs the helper as a .NET WebAssembly app of its own (`web/locdump`)
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("wasi") { return }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let proj = root.join("tools/locdump");
    for f in ["Program.cs", "Locdump.cs", "locdump.csproj"] { println!("cargo:rerun-if-changed={}", proj.join(f).display()) }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("locdump");
    let repo_sdk = root.join("tools/dotnet/dotnet");
    let dotnet = env::var_os("DOTNET").unwrap_or(if repo_sdk.is_file() { repo_sdk.into() } else { "dotnet".into() });
    // Windows gets a .NET Framework 4 exe (what osu! runs on, part of Windows); elsewhere a .NET 8 app run by `dotnet`
    let tfm = if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") { "net40" } else { "net8.0" };
    let built = Command::new(&dotnet).args(["build", "-c", "Release", "--nologo", "-v", "q", "-f", tfm, "-o"]).arg(&out).arg(&proj).status();
    if built.is_ok_and(|s| s.success()) { println!("cargo:rustc-cfg=locdump") } else { println!("cargo:warning=couldn't build tools/locdump (needs a .NET 8+ SDK); this osmium can't make its assets folder") }
}
