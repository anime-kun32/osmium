//! Importing packed beatmaps / skins found in the install.
//! Songs/: stable's BeatmapImport scan, run whenever song select (re)loads the library.
//! Skins/: stable has no such scan; `.osk` files are only imported when opened / dropped (file type 10).
//! The port applies that handler to every `.osk` in Skins/ at startup (without switching to the new skin).
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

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

/// The `.osk` handler: extract to the temp folder, merge into Skins/<name>, delete the archive, then lift a nested
/// folder up while the skin folder has no files (at most 5 times).
pub fn skins(skins: &Path, out: &mut Vec<Failure>) -> bool {
    let Ok(rd) = fs::read_dir(skins) else { return false };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("osk"))).collect();
    files.sort();
    for osk in &files {
        let name = osk.file_stem().unwrap().to_string_lossy().into_owned();
        let tmp = std::env::temp_dir().join("osu!").join(&name);
        let dest = skins.join(&name);
        let r = (|| -> io::Result<()> {
            fs::create_dir_all(&tmp)?;
            let mut bad = Vec::new();
            unzip(osk, &tmp, &mut bad)?;
            // FastZip without failure handlers throws on the first bad entry
            if !bad.is_empty() { return Err(io::ErrorKind::InvalidData.into()) }
            move_dir(&tmp, &dest)?;
            fs::remove_file(osk)?;
            for _ in 0..5 {
                if fs::read_dir(&dest)?.flatten().any(|e| e.path().is_file()) { break }
                let mut sub: Vec<PathBuf> = fs::read_dir(&dest)?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
                sub.sort();
                move_dir(sub.first().ok_or(io::ErrorKind::NotFound)?, &dest)?;
            }
            Ok(())
        })();
        if r.is_err() {
            let _ = fs::remove_dir_all(&tmp);
            out.push(Failure::Skin(osk.file_name().unwrap().to_string_lossy().into_owned()));
        }
    }
    !files.is_empty()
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
// shortcut: no zip64 / encryption, names without the UTF-8 flag are read as UTF-8 (stable: the system code page); upgrade if such archives turn up
fn unzip(zip: &Path, dest: &Path, bad: &mut Vec<String>) -> io::Result<()> {
    let mut f = File::open(zip)?;
    let len = f.seek(SeekFrom::End(0))?;
    let tail_len = len.min(22 + 65535);
    f.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0; tail_len as usize];
    f.read_exact(&mut tail)?;
    let eocd = (0..tail.len().saturating_sub(21)).rev().find(|&i| tail[i..i + 4] == [0x50, 0x4b, 5, 6]).ok_or(io::ErrorKind::InvalidData)?;
    let (u16_at, u32_at) = (|b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as usize, |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as u64);
    let (count, cd_size, cd_off) = (u16_at(&tail, eocd + 10), u32_at(&tail, eocd + 12), u32_at(&tail, eocd + 16));
    f.seek(SeekFrom::Start(cd_off))?;
    let mut cd = vec![0; cd_size as usize];
    f.read_exact(&mut cd)?;
    fs::create_dir_all(dest)?;
    let mut i = 0;
    for _ in 0..count {
        if cd.len() < i + 46 || cd[i..i + 4] != [0x50, 0x4b, 1, 2] { return Err(io::ErrorKind::InvalidData.into()) }
        let (flags, method, crc, csize, name_len) = (u16_at(&cd, i + 8), u16_at(&cd, i + 10), u32_at(&cd, i + 16) as u32, u32_at(&cd, i + 20), u16_at(&cd, i + 28));
        let local = u32_at(&cd, i + 42);
        let name = String::from_utf8_lossy(cd.get(i + 46..i + 46 + name_len).ok_or(io::ErrorKind::InvalidData)?).replace('\\', "/");
        i += 46 + name_len + u16_at(&cd, i + 30) + u16_at(&cd, i + 32);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// a stored + a deflated entry, built by hand
    fn zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        use std::io::Write;
        let (mut out, mut cd) = (Vec::new(), Vec::new());
        for &(name, data, deflate) in entries {
            let body = if deflate { let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default()); e.write_all(data).unwrap(); e.finish().unwrap() } else { data.to_vec() };
            let mut c = flate2::Crc::new();
            c.update(data);
            let method: u16 = if deflate { 8 } else { 0 };
            let off = out.len() as u32;
            let common = |v: &mut Vec<u8>| { v.extend(method.to_le_bytes()); v.extend([0; 4]); v.extend(c.sum().to_le_bytes()); v.extend((body.len() as u32).to_le_bytes()); v.extend((data.len() as u32).to_le_bytes()); v.extend((name.len() as u16).to_le_bytes()); v.extend([0; 2]); };
            out.extend([0x50, 0x4b, 3, 4, 20, 0, 0, 0]); common(&mut out); out.extend(name.as_bytes()); out.extend(&body);
            cd.extend([0x50, 0x4b, 1, 2, 20, 0, 20, 0, 0, 0]); common(&mut cd); cd.extend([0; 10]); cd.extend(off.to_le_bytes()); cd.extend(name.as_bytes());
        }
        let (off, n) = (out.len() as u32, entries.len() as u16);
        out.extend(&cd);
        out.extend([0x50, 0x4b, 5, 6, 0, 0, 0, 0]); out.extend(n.to_le_bytes()); out.extend(n.to_le_bytes());
        out.extend((cd.len() as u32).to_le_bytes()); out.extend(off.to_le_bytes()); out.extend([0; 2]);
        out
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
}
