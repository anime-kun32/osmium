//! English UI strings (`OsuString` key -> text), read from the user's own `osu!.exe` at runtime.
//! They are the string "en" of `osu.Properties.Resources`, parsed as `Key=Value` lines.
//! That resource sits in an assembly embedded as an encrypted manifest resource:
//! RC4 keyed by `RC4_KEY`, keeping RC4's i/j from the key schedule, mixed with a fixed table every byte.
use std::path::Path;

/// The key for build b20260924.1.
const RC4_KEY: [u8; 67] = [0x7b, 0x06, 0xa2, 0x4e, 0xc4, 0xde, 0xf0, 0xf8, 0x27, 0x52, 0x15, 0x46, 0xce, 0xcd, 0x6c, 0xa1, 0x4b, 0x4f, 0xbe, 0x60, 0xf0, 0xca, 0x4e, 0x61, 0x0c, 0xc3, 0x71, 0x0e, 0x89, 0x7e, 0x9a, 0x59, 0x1d, 0x4c, 0xd5, 0x80, 0x5c, 0xac, 0xb2, 0xc1, 0xe9, 0xf3, 0xec, 0xc8, 0xd3, 0xab, 0x90, 0xff, 0x46, 0x45, 0x77, 0x5a, 0xea, 0xd6, 0xfa, 0x31, 0x3f, 0x9a, 0x2d, 0x09, 0xaa, 0x9d, 0xda, 0xdd, 0xfd, 0x4c, 0xc7];

fn decrypt(d: &mut [u8]) {
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 { j = j.wrapping_add(RC4_KEY[i % RC4_KEY.len()]).wrapping_add(s[i]); s.swap(i, j as usize) }
    let mut i = 0u8;
    const T: [u8; 8] = [148, 68, 208, 52, 241, 93, 195, 220];
    let (mut b, mut b2) = (0usize, 0u8);
    for (k, x) in d.iter_mut().enumerate() {
        if b == 0 { i = i.wrapping_add(1); j = j.wrapping_add(s[i as usize]); s.swap(i as usize, j as usize); b2 = s[s[i as usize].wrapping_add(s[j as usize]) as usize] }
        b = (b + 1) & 31;
        *x ^= b2 ^ T[(k >> 2) & 3] ^ T[b & 3];
    }
}

/// File offset of `rva` in a PE image.
fn rva_to_off(pe: &[u8], rva: u32) -> Option<usize> {
    let u16_at = |o: usize| Some(u16::from_le_bytes(pe.get(o..o + 2)?.try_into().ok()?));
    let u32_at = |o: usize| Some(u32::from_le_bytes(pe.get(o..o + 4)?.try_into().ok()?));
    let coff = u32_at(0x3c)? as usize + 4;
    let secs = coff + 20 + u16_at(coff + 16)? as usize;
    (0..u16_at(coff + 2)? as usize).find_map(|n| {
        let s = secs + n * 40;
        let (vsize, va, raw) = (u32_at(s + 8)?, u32_at(s + 12)?, u32_at(s + 20)?);
        (rva >= va && rva < va + vsize).then(|| (raw + rva - va) as usize)
    })
}

/// The manifest resources of a .NET PE (CLI header resources directory: back-to-back u32-length-prefixed blobs).
fn manifest_blobs(pe: &[u8]) -> Option<Vec<&[u8]>> {
    let u32_at = |o: usize| Some(u32::from_le_bytes(pe.get(o..o + 4)?.try_into().ok()?));
    let opt = u32_at(0x3c)? as usize + 24;
    // CLI data directory (index 14) of a PE32 / PE32+ optional header
    let dd = opt + if u16::from_le_bytes(pe.get(opt..opt + 2)?.try_into().ok()?) == 0x20b { 112 } else { 96 };
    let cli = rva_to_off(pe, u32_at(dd + 14 * 8)?)?;
    let (rva, size) = (u32_at(cli + 24)?, u32_at(cli + 28)? as usize);
    let start = rva_to_off(pe, rva)?;
    let mut out = vec![];
    let mut p = start;
    while p + 4 <= start + size {
        let n = u32_at(p)? as usize;
        let Some(blob) = pe.get(p + 4..p + 4 + n) else { break };
        out.push(blob);
        // each resource starts 4-byte aligned (relative to the directory)
        p = start + ((p + 4 + n - start + 3) & !3);
    }
    Some(out)
}

/// English strings from `osu!.exe` in table order (= `OsuString` enum order), or None if it isn't the expected build.
/// The port's branding replaces "osu!" with "osmium!" in the text (the exe is only read).
pub fn english(exe: &Path) -> Option<Vec<(String, String)>> {
    let pe = std::fs::read(exe).ok()?;
    let text = manifest_blobs(&pe)?.into_iter().find_map(|b| {
        let mut d = b.to_vec();
        decrypt(&mut d);
        if !d.starts_with(b"MZ") { return None }
        crate::Resources::all(d).into_iter().find_map(|r| r.string("en"))
    })?;
    Some(table(&text))
}

/// `Key=Value` lines → table (branded, see `english`).
fn table(text: &str) -> Vec<(String, String)> {
    text.trim_start_matches('\u{feff}').lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| !k.is_empty()).map(|(k, v)| (k.to_string(), v.trim_end_matches('\r').replace("osu!", "osmium!"))).collect()
}

/// When `english` fails (e.g. a newer, rebuilt osu!.exe): `Localisation/en.txt`, downloaded first if missing. This is what stable
/// reads when its built-in text is empty, but ppy's copy dates from 2016 (11 newer keys missing, some old wording).
pub fn stale_english(inst: &Path) -> Option<Vec<(String, String)>> {
    if !file(inst, "en").exists() && !download(inst, "en") { return None }
    Some(table(&String::from_utf8(std::fs::read(file(inst, "en")).ok()?).ok()?))
}

/// `Localisation/<lang>.txt` of the install (stable keeps downloaded language files there).
pub fn file(inst: &Path, lang: &str) -> std::path::PathBuf { inst.join("Localisation").join(format!("{lang}.txt")) }

/// The table for `lang`: the English table with the `Key=Value` lines of `Localisation/<lang>.txt` laid over it
/// (keys that aren't `OsuString` names are skipped, as `Enum.Parse` throws for them). None if that file is missing or unreadable.
pub fn localised(english: &[(String, String)], inst: &Path, lang: &str) -> Option<Vec<(String, String)>> {
    if lang == "en" { return Some(english.to_vec()) }
    let text = String::from_utf8(std::fs::read(file(inst, lang)).ok()?).ok()?;
    let over: std::collections::HashMap<&str, &str> = text.trim_start_matches('\u{feff}').lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| !k.is_empty()).collect();
    Some(english.iter().map(|(k, v)| (k.clone(), over.get(k.as_str()).map_or_else(|| v.clone(), |o| o.trim_end_matches('\r').replace("osu!", "osmium!")))).collect())
}

/// Download `Localisation/<lang>.txt` from stable's release server (`https://m1.ppy.sh/release/Localisation/<lang>.txt?<date>`,
/// saved as `.txt.new`, then moved over the `.txt`). Blocking; true when the file is in place.
/// shortcut: shells out to curl (no HTTP crate in the workspace), switch to a crate if curl turns out to be missing on targets.
pub fn download(inst: &Path, lang: &str) -> bool {
    let dst = file(inst, lang);
    let tmp = dst.with_extension("txt.new");
    if std::fs::create_dir_all(dst.parent().unwrap()).is_err() { return false }
    let ok = std::process::Command::new("curl").args(["-fsSL", "--max-time", "30", "-o"]).arg(&tmp)
        .arg(format!("https://m1.ppy.sh/release/Localisation/{lang}.txt")).status().is_ok_and(|s| s.success());
    ok && std::fs::rename(&tmp, &dst).is_ok() || { let _ = std::fs::remove_file(&tmp); false }
}

/// The language for an empty / "unknown" `Language` setting: stable takes the UI culture name, its first two letters except for ms / vi / zh
/// (the full name). Here the culture comes from `LANG` (`pt_PT.UTF-8` → `pt-PT` → `pt`).
pub fn system_language() -> String {
    let v = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let name = v.split(['.', '@']).next().unwrap_or("").replace('_', "-");
    match name.get(..2) {
        Some("ms" | "vi" | "zh") => name,
        Some(p) if name != "POSIX" => p.into(),
        _ => "en".into(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn language_file_overlays_english() {
        let d = std::env::temp_dir().join("osm_loc_overlay");
        std::fs::create_dir_all(d.join("Localisation")).unwrap();
        std::fs::write(d.join("Localisation/ru.txt"), "\u{feff}Options_Options=Опции\r\nNotAKey=x\r\n=y\r\nOptions_HeaderBlurb=Настройка osu!\r\n").unwrap();
        let en = vec![("Options_Options".to_string(), "Options".to_string()), ("Options_HeaderBlurb".into(), "b".into()), ("General_Cancel".into(), "Cancel".into())];
        let ru = super::localised(&en, &d, "ru").unwrap();
        assert_eq!(ru, [("Options_Options".into(), "Опции".into()), ("Options_HeaderBlurb".into(), "Настройка osmium!".into()), ("General_Cancel".into(), "Cancel".into())]);
        assert!(super::localised(&en, &d, "ja").is_none());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn stale_english_reads_the_file() {
        let d = std::env::temp_dir().join("osm_loc_stale");
        std::fs::create_dir_all(d.join("Localisation")).unwrap();
        std::fs::write(d.join("Localisation/en.txt"), "Options_Options=Options\r\nOptions_HeaderBlurb=Change the way osu! behaves\r\n").unwrap();
        assert_eq!(super::stale_english(&d).unwrap(), [("Options_Options".into(), "Options".into()), ("Options_HeaderBlurb".into(), "Change the way osmium! behaves".into())]);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn real_install() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/osu!.exe");
        if !p.exists() { return }
        let en: std::collections::HashMap<_, _> = super::english(&p).expect("en table").into_iter().collect();
        assert_eq!(en["Options_Options"], "Options");
        assert_eq!(en["Options_HeaderBlurb"], "Change the way osmium! behaves");
        assert!(en.len() > 1200);
    }
}
