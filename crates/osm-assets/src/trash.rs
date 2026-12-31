//! Moving files and folders to the system's recycle bin (stable deletes beatmaps that way, silently: no prompt, no progress window).
use std::{io, path::Path};

/// Sends `path` (a file or a folder) to the recycle bin / trash.
pub fn send(path: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    if !path.exists() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let _forget = crate::ForgetListings;
    imp::send(&path)
}

#[cfg(windows)]
mod imp {
    use std::{io, os::windows::ffi::OsStrExt, path::Path};
    // SHFILEOPSTRUCTW: byte-packed on 32-bit Windows, natural alignment on 64-bit
    #[cfg_attr(target_pointer_width = "32", repr(C, packed(1)))]
    #[cfg_attr(target_pointer_width = "64", repr(C))]
    struct FileOp {
        hwnd: isize,
        func: u32,
        from: *const u16,
        to: *const u16,
        flags: u16,
        aborted: i32,
        mappings: isize,
        title: *const u16,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHFileOperationW(op: *mut FileOp) -> i32;
    }
    pub fn send(path: &Path) -> io::Result<()> {
        // double-NUL-terminated list of one path
        let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
        // FO_DELETE; FOF_ALLOWUNDO | FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI (stable's silent send)
        let mut op = FileOp {
            hwnd: 0,
            func: 3,
            from: from.as_ptr(),
            to: std::ptr::null(),
            flags: 0x40 | 0x4 | 0x10 | 0x400,
            aborted: 0,
            mappings: 0,
            title: std::ptr::null(),
        };
        match unsafe { SHFileOperationW(&mut op) } {
            0 => Ok(()),
            e => Err(io::Error::other(format!("SHFileOperation failed ({e:#x})"))),
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::{io, path::Path};
    pub fn send(path: &Path) -> io::Result<()> {
        let p = path
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let ok = crate::command("osascript")
            .args([
                "-e",
                &format!("tell application \"Finder\" to delete POSIX file \"{p}\""),
            ])
            .output()?
            .status
            .success();
        if ok {
            Ok(())
        } else {
            Err(io::Error::other("Finder refused to delete"))
        }
    }
}

/// The browser build and the Wii U: no system trash, so `$XDG_DATA_HOME/Trash/files` (in the page's own storage), a free name like the
/// freedesktop trash's. The Wii U has no environment, so its trash sits in the working folder.
#[cfg(any(target_os = "wasi", target_os = "cafe"))]
mod imp {
    use std::{
        fs, io,
        path::{Path, PathBuf},
    };
    pub fn send(path: &Path) -> io::Result<()> {
        let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
        // shortcut: a path on another drive than the working folder can't be moved there and so isn't deleted, give the console a trash per drive if that matters.
        #[cfg(target_os = "cafe")]
        let base = base.or_else(|| std::env::current_dir().ok());
        let files = base.ok_or(io::ErrorKind::NotFound)?.join("Trash/files");
        fs::create_dir_all(&files)?;
        let name = path
            .file_name()
            .ok_or(io::ErrorKind::InvalidInput)?
            .to_string_lossy()
            .into_owned();
        let to = (1..)
            .map(|n| {
                files.join(if n == 1 {
                    name.clone()
                } else {
                    format!("{name}.{n}")
                })
            })
            .find(|p| !p.exists())
            .unwrap();
        fs::rename(path, to)
    }
}

/// The freedesktop.org trash: the home trash, or `$topdir/.Trash-$uid` on the path's own file system.
#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use std::{
        fs,
        io::{self, Write},
        os::unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, MetadataExt},
        },
        path::{Path, PathBuf},
    };

    fn home_trash() -> Option<PathBuf> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
        Some(data.join("Trash"))
    }

    /// The mount point holding `p`: the last ancestor on the same device.
    fn top_dir(p: &Path) -> io::Result<PathBuf> {
        let dev = fs::symlink_metadata(p)?.dev();
        let mut top = p.to_path_buf();
        while let Some(up) = top.parent() {
            if fs::metadata(up)?.dev() != dev {
                break;
            }
            top = up.to_path_buf()
        }
        Ok(top)
    }

    /// RFC 2396 escaping of the path (`/` kept), as the spec's `Path=` key wants.
    fn escape(p: &Path) -> String {
        p.as_os_str()
            .as_bytes()
            .iter()
            .map(|&b| {
                if b.is_ascii_alphanumeric() || b"/-_.!~*'()".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    }

    fn now_local() -> String {
        let t = unsafe { libc::time(std::ptr::null_mut()) };
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&t, &mut tm) };
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }

    /// Into `trash`: reserve a free name with its `.trashinfo` (created exclusively), then rename; `shown` is the info file's path.
    fn into(trash: &Path, path: &Path, shown: &Path) -> io::Result<()> {
        let (files, info) = (trash.join("files"), trash.join("info"));
        for d in [trash, &files, &info] {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(d)?
        }
        let name = path
            .file_name()
            .ok_or(io::ErrorKind::InvalidInput)?
            .to_string_lossy()
            .into_owned();
        for n in 1.. {
            let base = if n == 1 {
                name.clone()
            } else {
                format!("{name}.{n}")
            };
            let info_path = info.join(format!("{base}.trashinfo"));
            let mut f = match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&info_path)
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            f.write_all(
                format!(
                    "[Trash Info]\nPath={}\nDeletionDate={}\n",
                    escape(shown),
                    now_local()
                )
                .as_bytes(),
            )?;
            return fs::rename(path, files.join(&base)).inspect_err(|_| {
                let _ = fs::remove_file(&info_path);
            });
        }
        unreachable!()
    }

    pub fn send(path: &Path) -> io::Result<()> {
        let home = home_trash().ok_or(io::ErrorKind::NotFound)?;
        match into(&home, path, path) {
            // another file system: its own top-directory trash, with the path relative to it
            Err(e)
                if e.raw_os_error() == Some(libc::EXDEV)
                    || (home.exists()
                        && fs::metadata(&home)?.dev() != fs::symlink_metadata(path)?.dev()) =>
            {
                let top = top_dir(path)?;
                let trash = top.join(format!(".Trash-{}", unsafe { libc::getuid() }));
                into(&trash, path, path.strip_prefix(&top).unwrap_or(path))
            }
            r => r,
        }
    }

    #[cfg(test)]
    #[test]
    fn folder_goes_to_the_trash_with_its_info() {
        let root = std::env::temp_dir().join(format!("osm-trash-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (trash, dir) = (root.join("Trash"), root.join("Songs").join("1 a b"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("x.osu"), "v14").unwrap();
        into(&trash, &dir, &dir).unwrap();
        assert!(!dir.exists() && trash.join("files/1 a b/x.osu").exists());
        let info = fs::read_to_string(trash.join("info/1 a b.trashinfo")).unwrap();
        assert!(info.contains("1%20a%20b") && info.contains("DeletionDate="));
        // the same name again gets a numbered slot
        fs::create_dir_all(&dir).unwrap();
        into(&trash, &dir, &dir).unwrap();
        assert!(trash.join("files/1 a b.2").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
