//! Builds the .NET helper `tools/osmium-locdump` into `osmium-locdump/` next to the binaries (the profile folder), where the game runs it
//! to read the English table and build version out of the user's `osu!.exe` (see `src/local.rs`). Needs a .NET 8+ SDK: `DOTNET`, else the
//! repo's `tools/dotnet/dotnet`, else `dotnet`; without one the build still succeeds and the helper has to be put there by hand.
//! No game files are read here: the binary contains none.
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=DOTNET");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let proj = root.join("tools/osmium-locdump");
    for f in ["Program.cs", "osmium-locdump.csproj"] { println!("cargo:rerun-if-changed={}", proj.join(f).display()) }
    // OUT_DIR = <profile>/build/<pkg>-<hash>/out
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let profile = out.ancestors().nth(3).expect("profile folder").join("osmium-locdump");
    let repo_sdk = root.join("tools/dotnet/dotnet");
    let dotnet = env::var_os("DOTNET").unwrap_or(if repo_sdk.is_file() { repo_sdk.into() } else { "dotnet".into() });
    let built = Command::new(&dotnet).args(["build", "-c", "Release", "--nologo", "-v", "q", "-o"]).arg(&profile).arg(&proj).status();
    if !built.is_ok_and(|s| s.success()) { println!("cargo:warning=couldn't build tools/osmium-locdump (needs a .NET 8+ SDK); put osmium-locdump/ next to osmium by hand") }
}
