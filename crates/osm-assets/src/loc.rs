//! English UI strings (`OsuString` key -> text), read from the user's own `osu!.exe` at runtime.
//! They are the string "en" of `osu.Properties.Resources`, parsed as `Key=Value` lines.
//! That resource sits in an assembly embedded as an encrypted manifest resource:
//! RC4 keyed by `RC4_KEY`, keeping RC4's i/j from the key schedule, mixed with a fixed table every byte.
use std::path::Path;

/// The key for build 2024.1219.0.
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
    Some(text.lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| !k.is_empty()).map(|(k, v)| (k.to_string(), v.trim_end_matches('\r').replace("osu!", "osmium!"))).collect())
}

#[cfg(test)]
mod tests {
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
