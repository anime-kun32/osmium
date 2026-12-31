//! Builds the .NET helper `tools/locdump`, which the binary embeds and runs to read the English table and build version out of
//! the user's `osu!.exe` (see `src/local.rs`); for Windows targets as a .NET Framework 4 exe. Needs a .NET 8+ SDK: `DOTNET`, else the repo's `tools/dotnet/dotnet`, else `dotnet`; without
//! one the build still succeeds, but the game can then only use an existing `assets` folder. No game files are read here.
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    println!("cargo:rerun-if-env-changed=DOTNET");
    println!("cargo::rustc-check-cfg=cfg(locdump)");
    println!("cargo::rustc-check-cfg=cfg(ffmpeg)");
    // the browser build never makes its assets folder: web/build.sh hands it a ready one
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("wasi") {
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    embed_ffmpeg(&root);
    let proj = root.join("tools/locdump");
    for f in ["Program.cs", "locdump.csproj"] {
        println!("cargo:rerun-if-changed={}", proj.join(f).display())
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("locdump");
    let repo_sdk = root.join("tools/dotnet/dotnet");
    let dotnet = env::var_os("DOTNET").unwrap_or(if repo_sdk.is_file() {
        repo_sdk.into()
    } else {
        "dotnet".into()
    });
    // Windows gets a .NET Framework 4 exe (what osu! runs on, part of Windows); elsewhere a .NET 8 app run by `dotnet`
    let tfm = if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        "net40"
    } else {
        "net8.0"
    };
    let built = Command::new(&dotnet)
        .args([
            "build", "-c", "Release", "--nologo", "-v", "q", "-f", tfm, "-o",
        ])
        .arg(&out)
        .arg(&proj)
        .status();
    match built {
        Ok(s) if s.success() => println!("cargo:rustc-cfg=locdump"),
        Ok(_) => println!("cargo:warning=tools/locdump ({tfm}) failed to compile (errors in this build script's stderr); this osmium can't make its assets folder"),
        Err(e) => println!("cargo:warning=couldn't run {} ({e}; needs a .NET 8+ SDK); this osmium can't make its assets folder", dotnet.to_string_lossy()),
    }
}

/// The FFmpeg `ffmpeg/build.sh` made for this target (`target/ffmpeg/<target>/`), gzipped into `OUT_DIR` with a list for
/// `src/ffmpeg.rs` to include; without one the game uses an FFmpeg on PATH.
fn embed_ffmpeg(root: &Path) {
    let target = env::var("TARGET").unwrap();
    let dir = root.join("target/ffmpeg").join(&target);
    let exe = if target.contains("windows") {
        ".exe"
    } else {
        ""
    };
    let files = [
        format!("ffmpeg{exe}"),
        format!("ffprobe{exe}"),
        "README.txt".into(),
        "COPYING.GPLv2".into(),
    ];
    for f in &files {
        println!("cargo:rerun-if-changed={}", dir.join(f).display())
    }
    if !files.iter().all(|f| dir.join(f).is_file()) {
        if ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-gnu"].contains(&target.as_str()) {
            println!("cargo:warning=no built-in FFmpeg for {target} (run ffmpeg/build.sh {target}); this osmium needs one on PATH for videos and export");
        }
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let (mut list, mut crc) = (
        String::from("const FILES: &[(&str, &[u8])] = &[\n"),
        flate2::Crc::new(),
    );
    for f in &files {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&fs::read(dir.join(f)).unwrap()).unwrap();
        let gz = gz.finish().unwrap();
        crc.update(&gz);
        fs::write(out.join(format!("{f}.gz")), &gz).unwrap();
        list += &format!("    ({f:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{f}.gz\"))),\n");
    }
    list += &format!("];\nconst STAMP: u32 = {};\n", crc.sum());
    fs::write(out.join("ffmpeg.rs"), list).unwrap();
    println!("cargo:rustc-cfg=ffmpeg");
}
