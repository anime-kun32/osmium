//! Builds the .NET helper `tools/locdump`, which the binary embeds and runs to read the English table and build version out of
//! the user's `osu!.exe` (see `src/local.rs`); for Windows targets as a .NET Framework 4 exe, for Linux and macOS as one file with the
//! parts of .NET it needs inside (gzipped; the first build downloads them from NuGet). Needs a .NET 10+ SDK: `DOTNET`, else the repo's `tools/dotnet/dotnet`, else `dotnet`; without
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
    // Windows gets a .NET Framework 4 exe (what osu! runs on, part of Windows); elsewhere .NET comes inside the helper
    let var = |k| env::var(k).unwrap_or_default();
    let os = var("CARGO_CFG_TARGET_OS");
    let rid = match os.as_str() {
        "windows" => None,
        "linux" | "macos" => {
            let os = match os.as_str() {
                "macos" => "osx",
                _ if var("CARGO_CFG_TARGET_ENV") == "musl" => "linux-musl",
                _ => "linux",
            };
            let arch = match var("CARGO_CFG_TARGET_ARCH").as_str() {
                "x86_64" => "x64",
                "aarch64" => "arm64",
                a => {
                    println!(
                        "cargo:warning=no .NET for {a}; this osmium can't make its assets folder"
                    );
                    return;
                }
            };
            Some(format!("{os}-{arch}"))
        }
        // Android and the Wii U get a ready assets folder, like the browser
        _ => return,
    };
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
    let mut cmd = Command::new(&dotnet);
    let tfm = match &rid {
        None => {
            cmd.arg("build");
            "net40"
        }
        Some(rid) => {
            cmd.args(["publish", "--self-contained", "-r", rid]);
            "net10.0"
        }
    };
    let built = cmd
        .args(["-c", "Release", "--nologo", "-v", "q", "-f", tfm, "-o"])
        .arg(&out)
        .arg(&proj)
        .status();
    match built {
        Ok(s) if s.success() => {
            if rid.is_some() {
                fs::write(out.join("locdump.gz"), gzip(&out.join("locdump"))).unwrap();
            }
            println!("cargo:rustc-cfg=locdump")
        }
        Ok(_) => println!("cargo:warning=tools/locdump ({tfm}) failed to compile (errors in this build script's stderr); this osmium can't make its assets folder"),
        Err(e) => println!("cargo:warning=couldn't run {} ({e}; needs a .NET 10+ SDK); this osmium can't make its assets folder", dotnet.to_string_lossy()),
    }
}

fn gzip(file: &Path) -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    gz.write_all(&fs::read(file).unwrap()).unwrap();
    gz.finish().unwrap()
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
        let gz = gzip(&dir.join(f));
        crc.update(&gz);
        fs::write(out.join(format!("{f}.gz")), &gz).unwrap();
        list += &format!("    ({f:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{f}.gz\"))),\n");
    }
    list += &format!("];\nconst STAMP: u32 = {};\n", crc.sum());
    fs::write(out.join("ffmpeg.rs"), list).unwrap();
    println!("cargo:rustc-cfg=ffmpeg");
}
