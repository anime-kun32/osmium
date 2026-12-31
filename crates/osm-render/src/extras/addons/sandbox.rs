//! The only file access add-ons get: paths relative to their own folder (read) or its `data` folder (read / write), checked so
//! nothing outside them can be named, also not through a symlink.
use std::path::{Component, Path, PathBuf};

/// Biggest file an add-on may read or write (bytes).
pub const MAX_FILE: u64 = 16 << 20;
/// Most an add-on's `data` folder may hold (bytes).
pub const MAX_DATA: u64 = 64 << 20;

/// `rel` inside `root`: plain names only (no absolute path, drive, `..`, `.` games, NUL or backslash), and once resolved (symlinks
/// followed) still inside `root`. `root` must exist. The file itself need not exist (a write), but its folder must resolve inside.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.len() > 512 || rel.contains(['\0', '\\', ':']) {
        return Err(format!("bad path '{rel}'"));
    }
    let p = Path::new(rel);
    if !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("path '{rel}' leaves the add-on's folder"));
    }
    let root = root
        .canonicalize()
        .map_err(|e| format!("add-on folder: {e}"))?;
    let full = root.join(p);
    // the deepest part that exists, resolved: a symlink anywhere along the way must still land inside the root
    let mut existing = full.as_path();
    while !existing.exists() {
        existing = existing.parent().ok_or("bad path")?
    }
    let real = existing.canonicalize().map_err(|e| e.to_string())?;
    if !real.starts_with(&root) {
        return Err(format!("path '{rel}' leaves the add-on's folder"));
    }
    let rest = full.strip_prefix(existing).unwrap_or(Path::new(""));
    Ok(if rest.as_os_str().is_empty() {
        real
    } else {
        real.join(rest)
    })
}

/// Bytes under `dir` (files only, not following symlinks).
pub fn folder_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => folder_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// Read `rel` from `root` (size-capped).
pub fn read(root: &Path, rel: &str) -> Result<Vec<u8>, String> {
    let p = resolve(root, rel)?;
    let m = std::fs::metadata(&p).map_err(|e| format!("{rel}: {e}"))?;
    if !m.is_file() {
        return Err(format!("{rel}: not a file"));
    }
    if m.len() > MAX_FILE {
        return Err(format!("{rel}: bigger than {} MiB", MAX_FILE >> 20));
    }
    std::fs::read(&p).map_err(|e| format!("{rel}: {e}"))
}

/// Write `bytes` to `rel` in the data folder `root` (created as needed), keeping the folder under its quota.
pub fn write(root: &Path, rel: &str, bytes: &[u8], append: bool) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let p = resolve(root, rel)?;
    if p.is_dir() {
        return Err(format!("{rel}: is a folder"));
    }
    let old = std::fs::metadata(&p).map_or(0, |m| m.len());
    let new = if append {
        old + bytes.len() as u64
    } else {
        bytes.len() as u64
    };
    if new > MAX_FILE {
        return Err(format!("{rel}: bigger than {} MiB", MAX_FILE >> 20));
    }
    if folder_size(root) - old + new > MAX_DATA {
        return Err(format!(
            "the add-on's data folder is full ({} MiB)",
            MAX_DATA >> 20
        ));
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?
    }
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(&p)
        .map_err(|e| format!("{rel}: {e}"))?;
    f.write_all(bytes).map_err(|e| format!("{rel}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside() {
        let d = std::env::temp_dir().join("osm_addon_sandbox");
        let _ = std::fs::remove_dir_all(&d);
        let root = d.join("data");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(d.join("secret.txt"), "x").unwrap();
        for bad in [
            "../secret.txt",
            "/etc/passwd",
            "sub/../../secret.txt",
            "C:\\x",
            "a\\..\\b",
            "./a",
            "",
            "a\0b",
        ] {
            assert!(resolve(&root, bad).is_err(), "{bad:?}");
        }
        assert!(resolve(&root, "sub/new.txt")
            .unwrap()
            .ends_with("data/sub/new.txt"));
        assert!(resolve(&root, "deep/er/file").is_ok());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&d, root.join("out")).unwrap();
            assert!(resolve(&root, "out/secret.txt").is_err());
            assert!(read(&root, "out/secret.txt").is_err());
        }
        write(&root, "sub/a.txt", b"hello", false).unwrap();
        write(&root, "sub/a.txt", b" world", true).unwrap();
        assert_eq!(read(&root, "sub/a.txt").unwrap(), b"hello world");
        assert!(write(&root, "big", &vec![0; MAX_FILE as usize + 1], false).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
}
