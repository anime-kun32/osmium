//! The FFmpeg osmium carries (`ffmpeg/build.sh`, embedded by `build.rs` when one was built for the target): written out to an `ffmpeg`
//! folder next to the binary on first use (again when the binary carries a different one), and run instead of one on PATH.
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[cfg(ffmpeg)]
include!(concat!(env!("OUT_DIR"), "/ffmpeg.rs"));
#[cfg(not(ffmpeg))]
const FILES: &[(&str, &[u8])] = &[];
#[cfg(not(ffmpeg))]
const STAMP: u32 = 0;

/// The built-in copy of `program` ("ffmpeg" / "ffprobe"), written out first if needed; None when this build carries none or it
/// couldn't be written (then the one on PATH runs).
pub fn path(program: &OsStr) -> Option<PathBuf> {
    let &(name, _) = FILES
        .iter()
        .find(|(n, _)| Path::new(n).file_stem() == Some(program))?;
    Some(ready()?.join(name))
}

/// The folder with the built-in FFmpeg, written out on the first call (the game calls this on a thread at start-up, so the first
/// video doesn't wait for it).
pub fn ready() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        // an AppImage carries its own on PATH, set up to run on the system's libc (the built-in one needs the build machine's)
        if FILES.is_empty() || crate::local::appimage() {
            return None;
        }
        unpack(&crate::local::base().join("ffmpeg"))
            .map_err(|e| {
                eprintln!("osmium: can't write out the built-in FFmpeg ({e}); using one on PATH")
            })
            .ok()
    })
    .as_deref()
}

fn unpack(dir: &Path) -> io::Result<PathBuf> {
    let stamp = STAMP.to_string();
    if fs::read_to_string(dir.join("stamp.txt")).is_ok_and(|s| s == stamp) {
        return Ok(dir.to_path_buf());
    }
    // written aside, then swapped in (another osmium may be doing the same)
    let tmp = dir.with_extension(format!("new{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)?;
    let written = (|| {
        for (name, gz) in FILES {
            let mut f = fs::File::create(tmp.join(name))?;
            io::copy(&mut flate2::read::GzDecoder::new(*gz), &mut f)?;
            #[cfg(unix)]
            f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        }
        fs::write(tmp.join("stamp.txt"), &stamp)
    })();
    if let Err(e) = written {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    let _ = fs::remove_dir_all(dir);
    if let Err(e) = fs::rename(&tmp, dir) {
        let _ = fs::remove_dir_all(&tmp);
        // another osmium got there first
        if fs::read_to_string(dir.join("stamp.txt")).is_ok_and(|s| s == stamp) {
            return Ok(dir.to_path_buf());
        }
        return Err(e);
    }
    Ok(dir.to_path_buf())
}

#[cfg(all(test, ffmpeg))]
mod tests {
    #[test]
    fn writes_out_a_working_ffmpeg() {
        let d = std::env::temp_dir().join(format!("osm-ffmpeg-{}", std::process::id()));
        let dir = super::unpack(&d).unwrap();
        // the second time it is already there
        super::unpack(&d).unwrap();
        let ran = std::process::Command::new(dir.join(super::FILES[0].0))
            .arg("-version")
            .output()
            .unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        assert!(
            ran.status.success()
                && String::from_utf8_lossy(&ran.stdout).contains("--enable-libx264")
        );
    }
}
