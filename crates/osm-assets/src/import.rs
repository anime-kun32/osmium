//! Importing packed beatmaps / skins found in the install.
//! Songs/: stable's BeatmapImport scan, run whenever song select (re)loads the library.
//! Skins/: stable has no such scan; `.osk` files are only imported when opened / dropped (file type 10).
//! The port applies that handler to every `.osk` in Skins/ at startup (without switching to the new skin).
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

/// A failure stable reports as a notification (default overload).
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// `BeatmapImport_FileCorrupt` {0} = file name; the file was moved to Songs/Failed
    Corrupt(String),
    /// "File path is too long. Consider renaming the file or containing directory. \nFile: {0}"
    PathTooLong(String),
    /// `BeatmapImport_FileInUse` {0} = file name
    InUse(String),
    /// "Error extracting files: \n" + one failed entry per line
    Extract(Vec<String>),
    /// "Unable to import skin \"{0}\"."
    Skin(String),
    /// a dropped package: "Error moving {0}. Path is too long." (Red, 1000 ms)
    MoveTooLong(String),
    /// a dropped package: "Error moving file {0}" (a message box in stable)
    Move(String),
}

/// Handles every loose file in the Songs folder; `importing` gets each file's name before it is imported. Returns the
/// folders it created or filled (stable's changed-folder list), `None` when nothing was imported.
pub fn songs(
    songs: &Path,
    out: &mut Vec<Failure>,
    importing: &mut dyn FnMut(&str),
) -> Option<Vec<PathBuf>> {
    let _forget = crate::ForgetListings;
    let (mut imported, mut changed) = (false, vec![]);
    let Ok(rd) = fs::read_dir(songs) else {
        return None;
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    for file in files {
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase)
            .unwrap_or_default();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
        match ext.as_str() {
            "db" => {
                let _ = fs::remove_file(&file);
            }
            // a loose .osu / audio file gets a folder of its own
            "osu" | "mp3" | "ogg" => {
                importing(&name);
                let dir = songs.join(&stem);
                if !dir.is_dir() && fs::create_dir_all(&dir).is_ok() {
                    changed.push(dir.clone())
                }
                if !dir.is_dir() {
                    failed(songs, &file, false, out)
                } else if !move_file(&file, &dir.join(&name))
                    && fs::copy(&file, dir.join(&name)).is_err()
                {
                    out.push(Failure::InUse(name))
                }
                imported = true;
            }
            "osz" | "zip" => {
                importing(&name);
                if let Some(d) = osz(songs, &file, out) {
                    if !changed.contains(&d) {
                        changed.push(d)
                    }
                }
                imported = true
            }
            _ => {}
        }
    }
    imported.then_some(changed)
}

fn osz(songs: &Path, file: &Path, out: &mut Vec<Failure>) -> Option<PathBuf> {
    let mut name = sanitise(
        &file
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .replace("-novid", ""),
    );
    let tmp = crate::temp_dir().join("osu!").join("_beatmaps");
    let _ = fs::remove_dir_all(&tmp);
    let mut bad = Vec::new();
    let r = (|| -> Result<PathBuf, bool> {
        unzip(file, &tmp, &mut bad).map_err(|_| false)?;
        if !bad.is_empty() {
            out.push(Failure::Extract(std::mem::take(&mut bad)));
            if !has_map(&tmp) {
                return Err(false);
            } // "Beatmap missing required files"
        }
        // stable's MAX_PATH guard (UTF-16 lengths): trim the folder name so the deepest file fits in 248
        let full = |p: &Path| {
            std::path::absolute(p)
                .unwrap_or(p.to_path_buf())
                .to_string_lossy()
                .encode_utf16()
                .count()
        };
        let (base, len) = (full(songs), name.encode_utf16().count());
        let deepest = if base + len * 2 >= 212 {
            longest(&tmp) - tmp.to_string_lossy().encode_utf16().count()
        } else {
            len
        };
        let over = (base + len + deepest) as i64 - 248;
        if over > 0 {
            if over >= len as i64 - 1 {
                return Err(true);
            }
            name = String::from_utf16_lossy(
                &name
                    .encode_utf16()
                    .take(len - over as usize)
                    .collect::<Vec<_>>(),
            );
        }
        move_dir(&tmp, &songs.join(&name)).map_err(|_| false)?;
        let _ = fs::remove_file(file);
        Ok(songs.join(&name))
    })();
    r.map_err(|too_long| {
        if !too_long && !bad.is_empty() {
            out.push(Failure::Extract(bad))
        }
        failed(songs, file, too_long, out);
        let _ = fs::remove_dir_all(&tmp);
    })
    .ok()
}

/// Reports the file and moves it to Songs/Failed
fn failed(songs: &Path, file: &Path, too_long: bool, out: &mut Vec<Failure>) {
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    let dir = songs.join("Failed");
    let _ = fs::create_dir_all(&dir);
    move_file(file, &dir.join(&name));
    out.push(if too_long {
        Failure::PathTooLong(name)
    } else {
        Failure::Corrupt(name)
    });
}

/// At least one .osu and one .mp3 / .ogg at the top level
fn has_map(dir: &Path) -> bool {
    let exts: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.path()
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase())
        })
        .collect();
    exts.iter().any(|e| e == "osu") && exts.iter().any(|e| e == "mp3" || e == "ogg")
}

/// The longest path (UTF-16 units) in a tree
fn longest(dir: &Path) -> usize {
    let mut n = dir.to_string_lossy().encode_utf16().count();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        n = n.max(if p.is_dir() {
            longest(&p)
        } else {
            p.to_string_lossy().encode_utf16().count()
        });
    }
    n
}

/// Drops Windows' invalid file-name characters and every '.'
fn sanitise(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !matches!(
                c,
                '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/' | '.' | '\0'..='\x1f'
            )
        })
        .collect()
}

/// Every `.osk` in Skins/ through the `.osk` handler (`osk`).
pub fn skins(skins: &Path, out: &mut Vec<Failure>) -> bool {
    let Ok(rd) = fs::read_dir(skins) else {
        return false;
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| {
            e.file_type()
                .is_ok_and(|t| t.is_file() || t.is_symlink() && e.path().is_file())
        })
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("osk")))
        .collect();
    files.sort();
    for f in &files {
        if let Err(e) = osk(skins, f) {
            out.push(e)
        }
    }
    !files.is_empty()
}

/// The `.osk` handler (type 10): move it into Skins/, extract to the temp folder, merge into Skins/<name>, delete the archive,
/// then lift a nested folder up while the skin folder has no files (at most 5 times). Returns the skin's folder name.
pub fn osk(skins: &Path, file: &Path) -> Result<String, Failure> {
    let _forget = crate::ForgetListings;
    let file_name = file.file_name().unwrap().to_string_lossy().into_owned();
    let name = file.file_stem().unwrap().to_string_lossy().into_owned();
    let tmp = crate::temp_dir().join("osu!").join(&name);
    let (dest, osk) = (skins.join(&name), skins.join(&file_name));
    let r = (|| -> io::Result<()> {
        move_file(file, &osk);
        fs::create_dir_all(&tmp)?;
        let mut bad = Vec::new();
        unzip(&osk, &tmp, &mut bad)?;
        // FastZip without failure handlers throws on the first bad entry
        if !bad.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        move_dir(&tmp, &dest)?;
        fs::remove_file(&osk)?;
        for _ in 0..5 {
            if fs::read_dir(&dest)?.flatten().any(|e| e.path().is_file()) {
                break;
            }
            let mut sub: Vec<PathBuf> = fs::read_dir(&dest)?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            sub.sort();
            move_dir(sub.first().ok_or(io::ErrorKind::NotFound)?, &dest)?;
        }
        Ok(())
    })();
    r.map(|_| name).map_err(|_| {
        let _ = fs::remove_dir_all(&tmp);
        Failure::Skin(file_name)
    })
}

/// The `.osz` / `.osz2` / `.zip` drop (types 1, 2, 4): moves the file into Songs/ for the next import; a name that would
/// pass stable's 248-character budget is cut (keeping the extension), or refused when that leaves ≤ 4 (osz2: 5) characters.
pub fn take_package(songs: &Path, file: &Path, osz2: bool) -> Result<(), Failure> {
    let _forget = crate::ForgetListings;
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    let base = std::path::absolute(songs)
        .unwrap_or(songs.to_path_buf())
        .to_string_lossy()
        .encode_utf16()
        .count();
    let len = name.encode_utf16().count();
    let mut to = name.clone();
    if base + len > 248 {
        let keep = len - (base + len - 248);
        if keep <= if osz2 { 5 } else { 4 } {
            return Err(Failure::MoveTooLong(name));
        }
        let ext = file
            .extension()
            .map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
        to = String::from_utf16_lossy(&name.encode_utf16().take(keep).collect::<Vec<_>>()) + &ext;
    }
    if move_file(file, &songs.join(&to)) {
        Ok(())
    } else {
        Err(Failure::Move(to))
    }
}

/// Stable's Songs `FileSystemWatcher` (created / deleted / renamed, subfolders included) on the OS's change
/// notifications. Events are reduced: an existing folder stands for itself, anything else for its folder; paths
/// containing "_tmp" are ignored.
pub struct Watch {
    songs: PathBuf,
    rx: Mutex<mpsc::Receiver<PathBuf>>,
    quiet: Arc<Mutex<Option<Instant>>>,
    _w: Option<notify::RecommendedWatcher>,
}

#[derive(Debug, PartialEq)]
pub enum Change {
    Root,
    Folder(PathBuf),
}

impl Watch {
    pub fn start(songs: PathBuf) -> Self {
        // shortcut: the browser and Wii U builds have no file-system events (notify would poll the whole Songs tree every 30 s, a stat
        // per file: through the page, or over the Wii U's SD card, which stalled the game; and it reports the game's own imports as new
        // files); nothing else writes their storage while the game runs, a picked osu! folder changed outside isn't seen
        if cfg!(any(target_os = "wasi", target_os = "cafe")) {
            return Self {
                songs,
                rx: Mutex::new(mpsc::channel().1),
                quiet: Default::default(),
                _w: None,
            };
        }
        use notify::{event::ModifyKind, event::RenameMode, EventKind, Watcher};
        let (tx, rx) = mpsc::channel();
        let quiet: Arc<Mutex<Option<Instant>>> = Default::default();
        let q = quiet.clone();
        let w = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
            let Ok(e) = e else { return };
            if q.lock().unwrap().is_some_and(|t| Instant::now() < t) {
                return;
            }
            // a rename reports its new name (FileSystemEventArgs.FullPath)
            let path = match e.kind {
                EventKind::Create(_)
                | EventKind::Remove(_)
                | EventKind::Modify(ModifyKind::Name(RenameMode::To | RenameMode::Any)) => {
                    e.paths.first()
                }
                EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => e.paths.last(),
                _ => None,
            };
            if let Some(p) = path {
                let _ = tx.send(p.clone());
            }
        })
        .and_then(|mut w| w.watch(&songs, notify::RecursiveMode::Recursive).map(|_| w));
        if let Err(e) = &w {
            eprintln!("watching {}: {e}", songs.display())
        }
        Self {
            songs,
            rx: Mutex::new(rx),
            quiet,
            _w: w.ok(),
        }
    }

    /// The changes since the last call.
    pub fn poll(&self) -> Vec<Change> {
        let changes: Vec<Change> = self
            .rx
            .lock()
            .unwrap()
            .try_iter()
            .filter(|p| !p.to_string_lossy().contains("_tmp"))
            .filter_map(|p| {
                let dir = if p.is_dir() {
                    p
                } else {
                    p.parent()?.to_path_buf()
                };
                Some(if dir == self.songs {
                    Change::Root
                } else {
                    Change::Folder(dir)
                })
            })
            .collect();
        if !changes.is_empty() {
            crate::forget_listings()
        }
        changes
    }

    /// Stop reporting (stable sets `EnableRaisingEvents = false` while it imports / processes).
    pub fn mute(&self) {
        *self.quiet.lock().unwrap() = Some(Instant::now() + std::time::Duration::from_secs(86400))
    }
    /// Report again, after the notifications of our own changes still in flight (200 ms).
    pub fn unmute(&self) {
        *self.quiet.lock().unwrap() = Some(Instant::now() + std::time::Duration::from_millis(200));
        self.rx.lock().unwrap().try_iter().for_each(drop)
    }
}

fn move_file(src: &Path, dst: &Path) -> bool {
    if src == dst {
        return true;
    }
    let _ = fs::remove_file(dst);
    fs::rename(src, dst).is_ok() || (fs::copy(src, dst).is_ok() && fs::remove_file(src).is_ok())
}

/// Merges `src` into `dst` (files overwrite), then deletes `src`
fn move_dir(src: &Path, dst: &Path) -> io::Result<()> {
    if src == dst {
        return Ok(());
    }
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)?.flatten() {
        let p = e.path();
        let to = dst.join(e.file_name());
        if p.is_dir() {
            move_dir(&p, &to)?
        } else if !move_file(&p, &to) {
            let _ = fs::copy(&p, &to);
            let _ = fs::remove_file(&p);
        }
    }
    fs::remove_dir_all(src).or_else(|e| if src.exists() { Err(e) } else { Ok(()) })
}

/// FastZip `ExtractZip(file, dir, ".*")`: an unreadable archive is an error; a bad entry is pushed to `bad` and skipped.
/// Names without the UTF-8 flag are code page 437 (SharpZipLib's default: the OEM code page, 437 on English Windows).
pub fn unzip(zip: &Path, dest: &Path, bad: &mut Vec<String>) -> io::Result<()> {
    let mut f = File::open(zip)?;
    let len = f.seek(SeekFrom::End(0))?;
    let tail_len = len.min(22 + 65535);
    f.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0; tail_len as usize];
    f.read_exact(&mut tail)?;
    let eocd = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| tail[i..i + 4] == [0x50, 0x4b, 5, 6])
        .ok_or(io::ErrorKind::InvalidData)?;
    let (u16_at, u32_at, u64_at) = (
        |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as usize,
        |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as u64,
        |b: &[u8], i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap()),
    );
    let (mut count, mut cd_size, mut cd_off) = (
        u16_at(&tail, eocd + 10) as u64,
        u32_at(&tail, eocd + 12),
        u32_at(&tail, eocd + 16),
    );
    // zip64: the locator just before the end record points at the zip64 end record
    if eocd >= 20 && tail[eocd - 20..eocd - 16] == [0x50, 0x4b, 6, 7] {
        let mut z = [0; 56];
        f.seek(SeekFrom::Start(u64_at(&tail, eocd - 12)))?;
        f.read_exact(&mut z)?;
        if z[..4] != [0x50, 0x4b, 6, 6] {
            return Err(io::ErrorKind::InvalidData.into());
        }
        (count, cd_size, cd_off) = (u64_at(&z, 32), u64_at(&z, 40), u64_at(&z, 48));
    }
    f.seek(SeekFrom::Start(cd_off))?;
    let mut cd = vec![0; usize::try_from(cd_size).map_err(|_| io::ErrorKind::InvalidData)?];
    f.read_exact(&mut cd)?;
    fs::create_dir_all(dest)?;
    let mut i = 0;
    for _ in 0..count {
        if cd.len() < i + 46 || cd[i..i + 4] != [0x50, 0x4b, 1, 2] {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let (flags, method, crc, mut csize, name_len, extra_len) = (
            u16_at(&cd, i + 8),
            u16_at(&cd, i + 10),
            u32_at(&cd, i + 16) as u32,
            u32_at(&cd, i + 20),
            u16_at(&cd, i + 28),
            u16_at(&cd, i + 30),
        );
        let (usize_32, mut local) = (u32_at(&cd, i + 24), u32_at(&cd, i + 42));
        let raw_name = cd
            .get(i + 46..i + 46 + name_len)
            .ok_or(io::ErrorKind::InvalidData)?;
        let name = if flags & 0x800 != 0 {
            String::from_utf8_lossy(raw_name).into_owned()
        } else {
            raw_name.iter().map(|&b| cp437(b)).collect()
        }
        .replace('\\', "/");
        // zip64 extra field (0x0001): the 64-bit values of the fields saturated at 0xFFFFFFFF, in order
        let mut extra = cd
            .get(i + 46 + name_len..i + 46 + name_len + extra_len)
            .ok_or(io::ErrorKind::InvalidData)?;
        while extra.len() >= 4 {
            let (id, n) = (u16_at(extra, 0), u16_at(extra, 2).min(extra.len() - 4));
            if id == 1 {
                let mut v = extra[4..4 + n]
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&c| u64::from_le_bytes(c));
                if usize_32 == 0xFFFF_FFFF {
                    v.next();
                }
                if csize == 0xFFFF_FFFF {
                    csize = v.next().unwrap_or(csize)
                }
                if local == 0xFFFF_FFFF {
                    local = v.next().unwrap_or(local)
                }
            }
            extra = &extra[4 + n..];
        }
        i += 46 + name_len + extra_len + u16_at(&cd, i + 32);
        // never write outside `dest`
        let parts: Vec<&str> = name
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        if parts.iter().any(|s| *s == ".." || s.contains(':')) {
            bad.push(name);
            continue;
        }
        let path = parts.iter().fold(dest.to_path_buf(), |p, s| p.join(s));
        if name.ends_with('/') {
            if fs::create_dir_all(&path).is_err() {
                bad.push(name)
            }
            continue;
        }
        let r = (|| -> io::Result<()> {
            if flags & 1 != 0 {
                return Err(io::ErrorKind::Unsupported.into());
            }
            let mut hdr = [0; 30];
            f.seek(SeekFrom::Start(local))?;
            f.read_exact(&mut hdr)?;
            f.seek(SeekFrom::Current(
                (u16_at(&hdr, 26) + u16_at(&hdr, 28)) as i64,
            ))?;
            let mut raw = (&mut f).take(csize);
            let mut data = Vec::new();
            match method {
                0 => {
                    raw.read_to_end(&mut data)?;
                }
                8 => {
                    flate2::read::DeflateDecoder::new(raw).read_to_end(&mut data)?;
                }
                _ => return Err(io::ErrorKind::Unsupported.into()),
            }
            let mut sum = flate2::Crc::new();
            sum.update(&data);
            if sum.sum() != crc {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if let Some(p) = path.parent() {
                fs::create_dir_all(p)?
            }
            fs::write(&path, data)
        })();
        if r.is_err() {
            bad.push(name)
        }
    }
    Ok(())
}

/// FastZip `CreateZip(zip, dir, recurse: true, "[^z]+$")`, how stable exports a skin: every file under `dir` whose name doesn't end in
/// 'z' (no .osz inside), deflated, named relative to `dir`, dated with its modification time; no folder entries.
/// shortcut: stable encodes non-ASCII names in code page 932 (Shift-JIS); here they are UTF-8 with the zip's UTF-8 flag, and there is no
/// zip64 (archives must stay under 4 GB); port a Shift-JIS table if other tools misread exported names.
pub fn zip_dir(dir: &Path, zip: &Path) -> io::Result<()> {
    use std::io::Write;
    fn walk(d: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
        let mut es: Vec<_> = fs::read_dir(d)?.flatten().map(|e| e.path()).collect();
        es.sort();
        for p in es {
            if p.is_dir() {
                walk(&p, out)?
            } else {
                out.push(p)
            }
        }
        Ok(())
    }
    let mut files = vec![];
    walk(dir, &mut files)?;
    files.retain(|f| !f.to_string_lossy().ends_with('z'));
    let too_big = || io::Error::other("export over 4 GB");
    let tmp = zip.with_extension("part");
    let (mut out, mut cd) = (io::BufWriter::new(File::create(&tmp)?), Vec::new());
    let (mut off, mut n) = (0u64, 0u16);
    let r = (|| -> io::Result<()> {
        for f in &files {
            let data = fs::read(f)?;
            let name = f
                .strip_prefix(dir)
                .unwrap_or(f)
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let mut e =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(&data)?;
            let body = e.finish()?;
            let mut crc = flate2::Crc::new();
            crc.update(&data);
            let (time, date) = dos_time(fs::metadata(f)?.modified().ok());
            let flags: u16 = if name.is_ascii() { 0 } else { 0x800 };
            let fields = |v: &mut Vec<u8>| -> io::Result<()> {
                for x in [flags, 8, time, date] {
                    v.extend(x.to_le_bytes())
                }
                v.extend(crc.sum().to_le_bytes());
                for x in [body.len(), data.len()] {
                    v.extend(u32::try_from(x).map_err(|_| too_big())?.to_le_bytes())
                }
                v.extend((name.len() as u16).to_le_bytes());
                v.extend(0u16.to_le_bytes());
                Ok(())
            };
            let mut local = vec![0x50, 0x4b, 3, 4, 20, 0];
            fields(&mut local)?;
            local.extend(name.as_bytes());
            out.write_all(&local)?;
            out.write_all(&body)?;
            cd.extend([0x50, 0x4b, 1, 2, 20, 0, 20, 0]);
            fields(&mut cd)?;
            cd.extend([0; 10]);
            cd.extend(u32::try_from(off).map_err(|_| too_big())?.to_le_bytes());
            cd.extend(name.as_bytes());
            off += (local.len() + body.len()) as u64;
            n = n
                .checked_add(1)
                .ok_or_else(|| io::Error::other("too many files"))?;
        }
        out.write_all(&cd)?;
        let mut end = vec![0x50, 0x4b, 5, 6, 0, 0, 0, 0];
        for x in [n, n] {
            end.extend(x.to_le_bytes())
        }
        end.extend((cd.len() as u32).to_le_bytes());
        end.extend(u32::try_from(off).map_err(|_| too_big())?.to_le_bytes());
        end.extend([0; 2]);
        out.write_all(&end)?;
        out.flush()
    })();
    drop(out);
    r.and_then(|_| fs::rename(&tmp, zip)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// (DOS time, DOS date) of `t` in local time; 1980-01-01 for anything earlier or unknown.
fn dos_time(t: Option<std::time::SystemTime>) -> (u16, u16) {
    let secs = t
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    let t = crate::local_time(secs);
    if t.year < 1980 {
        return (0, 0x21);
    }
    (
        ((t.hour << 11) | (t.minute << 5) | (t.second / 2)) as u16,
        (((t.year - 1980) << 9) | (t.month << 5) | t.day) as u16,
    )
}

/// IBM code page 437
fn cp437(b: u8) -> char {
    const HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
    if b < 0x80 {
        b as char
    } else {
        HIGH.chars().nth(b as usize - 0x80).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a stored + a deflated entry, built by hand
    fn zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        build(entries, false)
    }

    /// `z64`: every central size / offset saturated with a zip64 extra field, and the zip64 end records
    fn build(entries: &[(&str, &[u8], bool)], z64: bool) -> Vec<u8> {
        use std::io::Write;
        let (mut out, mut cd) = (Vec::new(), Vec::new());
        for &(name, data, deflate) in entries {
            let body = if deflate {
                let mut e =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            } else {
                data.to_vec()
            };
            let mut c = flate2::Crc::new();
            c.update(data);
            let method: u16 = if deflate { 8 } else { 0 };
            let off = out.len() as u32;
            let sat = |v: u32| if z64 { u32::MAX } else { v };
            let common = |v: &mut Vec<u8>, central: bool, extra: u16| {
                v.extend(method.to_le_bytes());
                v.extend([0; 4]);
                v.extend(c.sum().to_le_bytes());
                for x in [body.len() as u32, data.len() as u32] {
                    v.extend((if central { sat(x) } else { x }).to_le_bytes())
                }
                v.extend((name.len() as u16).to_le_bytes());
                v.extend(extra.to_le_bytes());
            };
            out.extend([0x50, 0x4b, 3, 4, 20, 0, 0, 0]);
            common(&mut out, false, 0);
            out.extend(name.as_bytes());
            out.extend(&body);
            cd.extend([0x50, 0x4b, 1, 2, 20, 0, 20, 0, 0, 0]);
            common(&mut cd, true, if z64 { 28 } else { 0 });
            cd.extend([0; 10]);
            cd.extend(sat(off).to_le_bytes());
            cd.extend(name.as_bytes());
            if z64 {
                cd.extend([1, 0, 24, 0]);
                for x in [data.len(), body.len(), off as usize] {
                    cd.extend((x as u64).to_le_bytes())
                }
            }
        }
        let (off, n) = (out.len() as u64, entries.len() as u64);
        out.extend(&cd);
        if z64 {
            let at = out.len() as u64;
            out.extend([0x50, 0x4b, 6, 6]);
            out.extend(44u64.to_le_bytes());
            out.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            for x in [n, n, cd.len() as u64, off] {
                out.extend(x.to_le_bytes())
            }
            out.extend([0x50, 0x4b, 6, 7, 0, 0, 0, 0]);
            out.extend(at.to_le_bytes());
            out.extend(1u32.to_le_bytes());
        }
        let (n16, sat32) = (if z64 { u16::MAX } else { n as u16 }, |v: u64| {
            if z64 {
                u32::MAX
            } else {
                v as u32
            }
        });
        out.extend([0x50, 0x4b, 5, 6, 0, 0, 0, 0]);
        out.extend(n16.to_le_bytes());
        out.extend(n16.to_le_bytes());
        out.extend(sat32(cd.len() as u64).to_le_bytes());
        out.extend(sat32(off).to_le_bytes());
        out.extend([0; 2]);
        out
    }

    #[test]
    fn exported_skin_reads_back() {
        let dir = std::env::temp_dir().join(format!("osm-zipdir-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let skin = dir.join("My Skin");
        fs::create_dir_all(skin.join("sub")).unwrap();
        fs::write(skin.join("skin.ini"), "[General]\nName: x").unwrap();
        fs::write(skin.join("sub").join("hit300\u{e9}.png"), vec![7u8; 5000]).unwrap();
        fs::write(skin.join("old.osz"), b"skipped").unwrap();
        zip_dir(&skin, &dir.join("My Skin.osk")).unwrap();
        let mut bad = vec![];
        unzip(&dir.join("My Skin.osk"), &dir.join("out"), &mut bad).unwrap();
        assert!(bad.is_empty());
        assert_eq!(
            fs::read_to_string(dir.join("out/skin.ini")).unwrap(),
            "[General]\nName: x"
        );
        assert_eq!(
            fs::read(dir.join("out/sub/hit300\u{e9}.png")).unwrap(),
            vec![7u8; 5000]
        );
        assert!(!dir.join("out/old.osz").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip64_and_cp437() {
        let dir = std::env::temp_dir().join(format!("osm-zip64-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("a.zip"),
            build(
                &[
                    ("x.osu", b"hello hello hello", true),
                    ("caf\u{e9}.mp3", b"m", false),
                ],
                true,
            ),
        )
        .unwrap();
        let mut bad = vec![];
        unzip(&dir.join("a.zip"), &dir.join("out"), &mut bad).unwrap();
        assert!(bad.is_empty());
        assert_eq!(
            fs::read(dir.join("out/x.osu")).unwrap(),
            b"hello hello hello"
        );
        // no UTF-8 flag: the name's bytes are code page 437 (é = 0x82), here they were written as UTF-8 (C3 A9 = ├⌐)
        assert!(dir.join("out/caf\u{251c}\u{2310}.mp3").is_file());
        assert_eq!(cp437(0x82), 'é');
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn imports_osz_and_osk() {
        let root = std::env::temp_dir().join(format!("osm-import-test-{}", std::process::id()));
        let (sd, kd) = (root.join("Songs"), root.join("Skins"));
        fs::create_dir_all(&sd).unwrap();
        fs::create_dir_all(&kd).unwrap();
        fs::write(
            sd.join("123 A - B.osz"),
            zip(&[
                ("a.osu", b"osu file format v14", true),
                ("audio.mp3", b"mp3", false),
                ("../evil", b"x", false),
            ]),
        )
        .unwrap();
        fs::write(sd.join("bad.osz"), b"not a zip").unwrap();
        fs::write(
            kd.join("My Skin.osk"),
            zip(&[("My Skin/skin.ini", b"[General]", true)]),
        )
        .unwrap();
        let mut out = Vec::new();
        let mut names = vec![];
        assert_eq!(
            songs(&sd, &mut out, &mut |n| names.push(n.to_string())),
            Some(vec![sd.join("123 A - B")])
        );
        assert_eq!(names, ["123 A - B.osz", "bad.osz"]);
        assert!(skins(&kd, &mut out));
        assert_eq!(
            fs::read(sd.join("123 A - B/a.osu")).unwrap(),
            b"osu file format v14"
        );
        assert!(
            sd.join("123 A - B/audio.mp3").is_file()
                && !sd.join("123 A - B.osz").exists()
                && !root.join("evil").exists()
        );
        assert!(sd.join("Failed/bad.osz").is_file());
        assert_eq!(
            out[..2],
            [
                Failure::Extract(vec!["../evil".into()]),
                Failure::Corrupt("bad.osz".into())
            ]
        );
        assert!(kd.join("My Skin/skin.ini").is_file() && !kd.join("My Skin.osk").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn watch_and_take_package() {
        let root = std::env::temp_dir().join(format!("osm-watch-test-{}", std::process::id()));
        let songs = root.join("Songs");
        fs::create_dir_all(songs.join("A")).unwrap();
        let w = Watch::start(songs.clone());
        let settle = || std::thread::sleep(std::time::Duration::from_millis(300));
        fs::write(root.join("x.osz"), b"z").unwrap();
        take_package(&songs, &root.join("x.osz"), false).unwrap();
        assert!(songs.join("x.osz").is_file() && !root.join("x.osz").exists());
        fs::write(songs.join("A/new.osu"), b"").unwrap();
        fs::create_dir(songs.join("B")).unwrap();
        fs::create_dir(songs.join("B_tmp")).unwrap();
        settle();
        let c = w.poll();
        assert_eq!(
            c,
            [
                Change::Root,
                Change::Folder(songs.join("A")),
                Change::Folder(songs.join("B"))
            ]
        );
        w.mute();
        fs::write(songs.join("A/other.osu"), b"").unwrap();
        settle();
        w.unmute();
        assert!(w.poll().is_empty());
        std::thread::sleep(std::time::Duration::from_millis(250));
        fs::remove_file(songs.join("A/other.osu")).unwrap();
        settle();
        assert_eq!(w.poll(), [Change::Folder(songs.join("A"))]);
        fs::remove_dir_all(&root).unwrap();
    }
}
