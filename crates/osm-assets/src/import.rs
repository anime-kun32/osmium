//! Importing packed beatmaps / skins found in the install.
//! Songs/: stable's BeatmapImport scan, run whenever song select (re)loads the library.
//! Skins/: stable has no such scan; `.osk` files are only imported when opened / dropped (file type 10).
//! The port applies that handler to every `.osk` in Skins/ at startup (without switching to the new skin).
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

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

/// Handles every loose file in the Songs folder. Returns whether anything was imported.
pub fn songs(songs: &Path, out: &mut Vec<Failure>) -> bool {
    let mut imported = false;
    let Ok(rd) = fs::read_dir(songs) else { return false };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    files.sort();
    for file in files {
        let ext = file.extension().and_then(|e| e.to_str()).map(str::to_lowercase).unwrap_or_default();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
        match ext.as_str() {
            "db" => { let _ = fs::remove_file(&file); }
            // a loose .osu / audio file gets a folder of its own
            "osu" | "mp3" | "ogg" => {
                let dir = songs.join(&stem);
                if fs::create_dir_all(&dir).is_err() { failed(songs, &file, false, out) }
                else if !move_file(&file, &dir.join(&name)) && fs::copy(&file, dir.join(&name)).is_err() { out.push(Failure::InUse(name)) }
                imported = true;
            }
            "osz" | "zip" => { osz(songs, &file, out); imported = true }
            _ => {}
        }
    }
    imported
}

fn osz(songs: &Path, file: &Path, out: &mut Vec<Failure>) {
    let mut name = sanitise(&file.file_stem().unwrap().to_string_lossy().replace("-novid", ""));
    let tmp = std::env::temp_dir().join("osu!").join("_beatmaps");
    let _ = fs::remove_dir_all(&tmp);
    let mut bad = Vec::new();
    let r = (|| -> Result<(), bool> {
        unzip(file, &tmp, &mut bad).map_err(|_| false)?;
        if !bad.is_empty() {
            out.push(Failure::Extract(std::mem::take(&mut bad)));
            if !has_map(&tmp) { return Err(false) } // "Beatmap missing required files"
        }
        // stable's MAX_PATH guard (UTF-16 lengths): trim the folder name so the deepest file fits in 248
        let full = |p: &Path| std::path::absolute(p).unwrap_or(p.to_path_buf()).to_string_lossy().encode_utf16().count();
        let (base, len) = (full(songs), name.encode_utf16().count());
        let deepest = if base + len * 2 >= 212 { longest(&tmp) - tmp.to_string_lossy().encode_utf16().count() } else { len };
        let over = (base + len + deepest) as i64 - 248;
        if over > 0 {
            if over >= len as i64 - 1 { return Err(true) }
            name = String::from_utf16_lossy(&name.encode_utf16().take(len - over as usize).collect::<Vec<_>>());
        }
        move_dir(&tmp, &songs.join(&name)).map_err(|_| false)?;
        let _ = fs::remove_file(file);
        Ok(())
    })();
    if let Err(too_long) = r {
        if !too_long && !bad.is_empty() { out.push(Failure::Extract(bad)) }
        failed(songs, file, too_long, out);
        let _ = fs::remove_dir_all(&tmp);
    }
}

/// Reports the file and moves it to Songs/Failed
fn failed(songs: &Path, file: &Path, too_long: bool, out: &mut Vec<Failure>) {
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    let dir = songs.join("Failed");
    let _ = fs::create_dir_all(&dir);
    move_file(file, &dir.join(&name));
    out.push(if too_long { Failure::PathTooLong(name) } else { Failure::Corrupt(name) });
}

/// At least one .osu and one .mp3 / .ogg at the top level
fn has_map(dir: &Path) -> bool {
    let exts: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.path().extension().map(|x| x.to_string_lossy().to_lowercase())).collect();
    exts.iter().any(|e| e == "osu") && exts.iter().any(|e| e == "mp3" || e == "ogg")
}

/// The longest path (UTF-16 units) in a tree
fn longest(dir: &Path) -> usize {
    let mut n = dir.to_string_lossy().encode_utf16().count();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        n = n.max(if p.is_dir() { longest(&p) } else { p.to_string_lossy().encode_utf16().count() });
    }
    n
}

/// Drops Windows' invalid file-name characters and every '.'
fn sanitise(s: &str) -> String {
    s.chars().filter(|&c| !matches!(c, '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/' | '.' | '\0'..='\x1f')).collect()
}

/// Every `.osk` in Skins/ through the `.osk` handler (`osk`).
pub fn skins(skins: &Path, out: &mut Vec<Failure>) -> bool {
    let Ok(rd) = fs::read_dir(skins) else { return false };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("osk"))).collect();
    files.sort();
    for f in &files { if let Err(e) = osk(skins, f) { out.push(e) } }
    !files.is_empty()
}

/// The `.osk` handler (type 10): move it into Skins/, extract to the temp folder, merge into Skins/<name>, delete the archive,
/// then lift a nested folder up while the skin folder has no files (at most 5 times). Returns the skin's folder name.
pub fn osk(skins: &Path, file: &Path) -> Result<String, Failure> {
    let file_name = file.file_name().unwrap().to_string_lossy().into_owned();
    let name = file.file_stem().unwrap().to_string_lossy().into_owned();
    let tmp = std::env::temp_dir().join("osu!").join(&name);
    let (dest, osk) = (skins.join(&name), skins.join(&file_name));
    let r = (|| -> io::Result<()> {
        move_file(file, &osk);
        fs::create_dir_all(&tmp)?;
        let mut bad = Vec::new();
        unzip(&osk, &tmp, &mut bad)?;
        // FastZip without failure handlers throws on the first bad entry
        if !bad.is_empty() { return Err(io::ErrorKind::InvalidData.into()) }
        move_dir(&tmp, &dest)?;
        fs::remove_file(&osk)?;
        for _ in 0..5 {
            if fs::read_dir(&dest)?.flatten().any(|e| e.path().is_file()) { break }
            let mut sub: Vec<PathBuf> = fs::read_dir(&dest)?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            sub.sort();
            move_dir(sub.first().ok_or(io::ErrorKind::NotFound)?, &dest)?;
        }
        Ok(())
    })();
    r.map(|_| name).map_err(|_| { let _ = fs::remove_dir_all(&tmp); Failure::Skin(file_name) })
}

/// The `.osz` / `.osz2` / `.zip` drop (types 1, 2, 4): moves the file into Songs/ for the next import; a name that would
/// pass stable's 248-character budget is cut (keeping the extension), or refused when that leaves ≤ 4 (osz2: 5) characters.
pub fn take_package(songs: &Path, file: &Path, osz2: bool) -> Result<(), Failure> {
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    let base = std::path::absolute(songs).unwrap_or(songs.to_path_buf()).to_string_lossy().encode_utf16().count();
    let len = name.encode_utf16().count();
    let mut to = name.clone();
    if base + len > 248 {
        let keep = len - (base + len - 248);
        if keep <= if osz2 { 5 } else { 4 } { return Err(Failure::MoveTooLong(name)) }
        let ext = file.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
        to = String::from_utf16_lossy(&name.encode_utf16().take(keep).collect::<Vec<_>>()) + &ext;
    }
    if move_file(file, &songs.join(&to)) { Ok(()) } else { Err(Failure::Move(to)) }
}

/// Stable's Songs `FileSystemWatcher` (created / deleted / renamed, subfolders included), polled once a second on a
/// thread: a file appearing or going away bumps its folder's mtime, so the snapshot is the mtimes of Songs/ and its folders ("_tmp" ignored).
// shortcut: one folder level deep (stable watches the whole tree), deeper changes go unnoticed; upgrade with OS notifications if needed
pub struct Watch { songs: PathBuf, changed: Arc<AtomicBool>, base: Arc<Mutex<Snapshot>> }

type Snapshot = Vec<(PathBuf, Option<std::time::SystemTime>)>;

fn snapshot(songs: &Path) -> Snapshot {
    let mut v: Snapshot = std::iter::once(songs.to_path_buf()).chain(fs::read_dir(songs).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()))
        .filter(|p| !p.to_string_lossy().contains("_tmp")).map(|p| { let t = fs::metadata(&p).and_then(|m| m.modified()).ok(); (p, t) }).collect();
    v.sort();
    v
}

impl Watch {
    pub fn start(songs: PathBuf) -> Self {
        let (changed, base) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(snapshot(&songs))));
        let (c, b, dir) = (changed.clone(), base.clone(), songs.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let now = snapshot(&dir);
            let mut base = b.lock().unwrap();
            if now != *base { c.store(true, Relaxed); *base = now }
        });
        Self { songs, changed, base }
    }
    /// Something in Songs/ changed since the last call.
    pub fn changed(&self) -> bool { self.changed.swap(false, Relaxed) }
    /// After an import: the current state is the baseline (stable turns the watcher off while it imports).
    pub fn rebase(&self) { *self.base.lock().unwrap() = snapshot(&self.songs); self.changed.store(false, Relaxed) }
}

fn move_file(src: &Path, dst: &Path) -> bool {
    if src == dst { return true }
    let _ = fs::remove_file(dst);
    fs::rename(src, dst).is_ok() || (fs::copy(src, dst).is_ok() && fs::remove_file(src).is_ok())
}

/// Merges `src` into `dst` (files overwrite), then deletes `src`
fn move_dir(src: &Path, dst: &Path) -> io::Result<()> {
    if src == dst { return Ok(()) }
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)?.flatten() {
        let p = e.path();
        let to = dst.join(e.file_name());
        if p.is_dir() { move_dir(&p, &to)? } else if !move_file(&p, &to) { let _ = fs::copy(&p, &to); let _ = fs::remove_file(&p); }
    }
    fs::remove_dir_all(src).or_else(|e| if src.exists() { Err(e) } else { Ok(()) })
}

/// FastZip `ExtractZip(file, dir, ".*")`: an unreadable archive is an error; a bad entry is pushed to `bad` and skipped.
/// Names without the UTF-8 flag are code page 437 (SharpZipLib's default: the OEM code page, 437 on English Windows).
fn unzip(zip: &Path, dest: &Path, bad: &mut Vec<String>) -> io::Result<()> {
    let mut f = File::open(zip)?;
    let len = f.seek(SeekFrom::End(0))?;
    let tail_len = len.min(22 + 65535);
    f.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0; tail_len as usize];
    f.read_exact(&mut tail)?;
    let eocd = (0..tail.len().saturating_sub(21)).rev().find(|&i| tail[i..i + 4] == [0x50, 0x4b, 5, 6]).ok_or(io::ErrorKind::InvalidData)?;
    let (u16_at, u32_at, u64_at) = (|b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as usize, |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as u64,
        |b: &[u8], i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap()));
    let (mut count, mut cd_size, mut cd_off) = (u16_at(&tail, eocd + 10) as u64, u32_at(&tail, eocd + 12), u32_at(&tail, eocd + 16));
    // zip64: the locator just before the end record points at the zip64 end record
    if eocd >= 20 && tail[eocd - 20..eocd - 16] == [0x50, 0x4b, 6, 7] {
        let mut z = [0; 56];
        f.seek(SeekFrom::Start(u64_at(&tail, eocd - 12)))?;
        f.read_exact(&mut z)?;
        if z[..4] != [0x50, 0x4b, 6, 6] { return Err(io::ErrorKind::InvalidData.into()) }
        (count, cd_size, cd_off) = (u64_at(&z, 32), u64_at(&z, 40), u64_at(&z, 48));
    }
    f.seek(SeekFrom::Start(cd_off))?;
    let mut cd = vec![0; usize::try_from(cd_size).map_err(|_| io::ErrorKind::InvalidData)?];
    f.read_exact(&mut cd)?;
    fs::create_dir_all(dest)?;
    let mut i = 0;
    for _ in 0..count {
        if cd.len() < i + 46 || cd[i..i + 4] != [0x50, 0x4b, 1, 2] { return Err(io::ErrorKind::InvalidData.into()) }
        let (flags, method, crc, mut csize, name_len, extra_len) = (u16_at(&cd, i + 8), u16_at(&cd, i + 10), u32_at(&cd, i + 16) as u32, u32_at(&cd, i + 20), u16_at(&cd, i + 28), u16_at(&cd, i + 30));
        let (usize_32, mut local) = (u32_at(&cd, i + 24), u32_at(&cd, i + 42));
        let raw_name = cd.get(i + 46..i + 46 + name_len).ok_or(io::ErrorKind::InvalidData)?;
        let name = if flags & 0x800 != 0 { String::from_utf8_lossy(raw_name).into_owned() } else { raw_name.iter().map(|&b| cp437(b)).collect() }.replace('\\', "/");
        // zip64 extra field (0x0001): the 64-bit values of the fields saturated at 0xFFFFFFFF, in order
        let mut extra = cd.get(i + 46 + name_len..i + 46 + name_len + extra_len).ok_or(io::ErrorKind::InvalidData)?;
        while extra.len() >= 4 {
            let (id, n) = (u16_at(extra, 0), u16_at(extra, 2).min(extra.len() - 4));
            if id == 1 {
                let mut v = extra[4..4 + n].chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().unwrap()));
                if usize_32 == 0xFFFF_FFFF { v.next(); }
                if csize == 0xFFFF_FFFF { csize = v.next().unwrap_or(csize) }
                if local == 0xFFFF_FFFF { local = v.next().unwrap_or(local) }
            }
            extra = &extra[4 + n..];
        }
        i += 46 + name_len + extra_len + u16_at(&cd, i + 32);
        // never write outside `dest`
        let parts: Vec<&str> = name.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
        if parts.iter().any(|s| *s == ".." || s.contains(':')) { bad.push(name); continue }
        let path = parts.iter().fold(dest.to_path_buf(), |p, s| p.join(s));
        if name.ends_with('/') { if fs::create_dir_all(&path).is_err() { bad.push(name) } continue }
        let r = (|| -> io::Result<()> {
            if flags & 1 != 0 { return Err(io::ErrorKind::Unsupported.into()) }
            let mut hdr = [0; 30];
            f.seek(SeekFrom::Start(local))?;
            f.read_exact(&mut hdr)?;
            f.seek(SeekFrom::Current((u16_at(&hdr, 26) + u16_at(&hdr, 28)) as i64))?;
            let mut raw = (&mut f).take(csize);
            let mut data = Vec::new();
            match method {
                0 => { raw.read_to_end(&mut data)?; }
                8 => { flate2::read::DeflateDecoder::new(raw).read_to_end(&mut data)?; }
                _ => return Err(io::ErrorKind::Unsupported.into()),
            }
            let mut sum = flate2::Crc::new();
            sum.update(&data);
            if sum.sum() != crc { return Err(io::ErrorKind::InvalidData.into()) }
            if let Some(p) = path.parent() { fs::create_dir_all(p)? }
            fs::write(&path, data)
        })();
        if r.is_err() { bad.push(name) }
    }
    Ok(())
}

/// IBM code page 437
fn cp437(b: u8) -> char {
    const HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
    if b < 0x80 { b as char } else { HIGH.chars().nth(b as usize - 0x80).unwrap() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a stored + a deflated entry, built by hand
    fn zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> { build(entries, false) }

    /// `z64`: every central size / offset saturated with a zip64 extra field, and the zip64 end records
    fn build(entries: &[(&str, &[u8], bool)], z64: bool) -> Vec<u8> {
        use std::io::Write;
        let (mut out, mut cd) = (Vec::new(), Vec::new());
        for &(name, data, deflate) in entries {
            let body = if deflate { let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default()); e.write_all(data).unwrap(); e.finish().unwrap() } else { data.to_vec() };
            let mut c = flate2::Crc::new();
            c.update(data);
            let method: u16 = if deflate { 8 } else { 0 };
            let off = out.len() as u32;
            let sat = |v: u32| if z64 { u32::MAX } else { v };
            let common = |v: &mut Vec<u8>, central: bool, extra: u16| { v.extend(method.to_le_bytes()); v.extend([0; 4]); v.extend(c.sum().to_le_bytes());
                for x in [body.len() as u32, data.len() as u32] { v.extend((if central { sat(x) } else { x }).to_le_bytes()) } v.extend((name.len() as u16).to_le_bytes()); v.extend(extra.to_le_bytes()); };
            out.extend([0x50, 0x4b, 3, 4, 20, 0, 0, 0]); common(&mut out, false, 0); out.extend(name.as_bytes()); out.extend(&body);
            cd.extend([0x50, 0x4b, 1, 2, 20, 0, 20, 0, 0, 0]); common(&mut cd, true, if z64 { 28 } else { 0 }); cd.extend([0; 10]); cd.extend(sat(off).to_le_bytes()); cd.extend(name.as_bytes());
            if z64 { cd.extend([1, 0, 24, 0]); for x in [data.len(), body.len(), off as usize] { cd.extend((x as u64).to_le_bytes()) } }
        }
        let (off, n) = (out.len() as u64, entries.len() as u64);
        out.extend(&cd);
        if z64 {
            let at = out.len() as u64;
            out.extend([0x50, 0x4b, 6, 6]); out.extend(44u64.to_le_bytes()); out.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            for x in [n, n, cd.len() as u64, off] { out.extend(x.to_le_bytes()) }
            out.extend([0x50, 0x4b, 6, 7, 0, 0, 0, 0]); out.extend(at.to_le_bytes()); out.extend(1u32.to_le_bytes());
        }
        let (n16, sat32) = (if z64 { u16::MAX } else { n as u16 }, |v: u64| if z64 { u32::MAX } else { v as u32 });
        out.extend([0x50, 0x4b, 5, 6, 0, 0, 0, 0]); out.extend(n16.to_le_bytes()); out.extend(n16.to_le_bytes());
        out.extend(sat32(cd.len() as u64).to_le_bytes()); out.extend(sat32(off).to_le_bytes()); out.extend([0; 2]);
        out
    }

    #[test]
    fn zip64_and_cp437() {
        let dir = std::env::temp_dir().join(format!("osm-zip64-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.zip"), build(&[("x.osu", b"hello hello hello", true), ("caf\u{e9}.mp3", b"m", false)], true)).unwrap();
        let mut bad = vec![];
        unzip(&dir.join("a.zip"), &dir.join("out"), &mut bad).unwrap();
        assert!(bad.is_empty());
        assert_eq!(fs::read(dir.join("out/x.osu")).unwrap(), b"hello hello hello");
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
        fs::write(sd.join("123 A - B.osz"), zip(&[("a.osu", b"osu file format v14", true), ("audio.mp3", b"mp3", false), ("../evil", b"x", false)])).unwrap();
        fs::write(sd.join("bad.osz"), b"not a zip").unwrap();
        fs::write(kd.join("My Skin.osk"), zip(&[("My Skin/skin.ini", b"[General]", true)])).unwrap();
        let mut out = Vec::new();
        assert!(songs(&sd, &mut out));
        assert!(skins(&kd, &mut out));
        assert_eq!(fs::read(sd.join("123 A - B/a.osu")).unwrap(), b"osu file format v14");
        assert!(sd.join("123 A - B/audio.mp3").is_file() && !sd.join("123 A - B.osz").exists() && !root.join("evil").exists());
        assert!(sd.join("Failed/bad.osz").is_file());
        assert_eq!(out[..2], [Failure::Extract(vec!["../evil".into()]), Failure::Corrupt("bad.osz".into())]);
        assert!(kd.join("My Skin/skin.ini").is_file() && !kd.join("My Skin.osk").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn watch_and_take_package() {
        let root = std::env::temp_dir().join(format!("osm-watch-test-{}", std::process::id()));
        let songs = root.join("Songs");
        fs::create_dir_all(&songs).unwrap();
        let w = Watch::start(songs.clone());
        std::thread::sleep(std::time::Duration::from_millis(300));
        fs::write(root.join("x.osz"), b"z").unwrap();
        take_package(&songs, &root.join("x.osz"), false).unwrap();
        assert!(songs.join("x.osz").is_file() && !root.join("x.osz").exists());
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(w.changed() && !w.changed());
        w.rebase();
        fs::create_dir(songs.join("new")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert!(w.changed());
        fs::remove_dir_all(&root).unwrap();
    }
}
