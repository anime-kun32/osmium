//! `.osz2` reader (stable's, = osu-stream's `MapPackage`): used for the built-in intro tracks
//! (`bgm_welcome_circles`, `bgm_welcome_christmas`). Layout: "EC 48 4F", version, IV[16], 3 hashes[16], metadata, file names,
//! XTEA-encrypted known plaintext (key check), masked length + XXTEA-encrypted file table, XXTEA-encrypted file bodies.
//! Key = MD5(creator + "yhxyfjo5" + beatmapSetID). Every `Read` call of stable's crypto stream decrypts its own buffer, so the
//! read sizes below mirror the BinaryReader calls exactly. Cross-checked against Lekuruu/osz2.py.
//! shortcut: the MD5 integrity hashes are not verified (the known-plaintext check still rejects a wrong key).

const DELTA: u32 = 0x9E37_79B9;

/// FastRandom(1990).NextBytes(64)
const KNOWN_PLAIN: [u8; 64] = [
    0x55, 0xAA, 0x74, 0x10, 0x2B, 0x56, 0xB3, 0x9E, 0x25, 0x9E, 0xFE, 0xB7, 0xBE, 0x06, 0xFC, 0xF2,
    0xB6, 0x3C, 0x6F, 0x47, 0x7E, 0x38, 0x69, 0x43, 0x80, 0x89, 0x25, 0x00, 0xCC, 0xB6, 0xFE, 0x12,
    0xA9, 0xB2, 0x4A, 0x2C, 0x96, 0xD5, 0xEA, 0x26, 0x42, 0x31, 0xAF, 0x0A, 0x0D, 0xAE, 0x00, 0xED,
    0xFE, 0x96, 0xA6, 0x94, 0x99, 0xA7, 0x90, 0xE4, 0x68, 0xBF, 0xC6, 0x97, 0x5B, 0x1B, 0x5E, 0x7F,
];

struct Key {
    w: [u32; 4],
    b: [u8; 16],
}

fn words(b: &[u8]) -> Vec<u32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|&c| u32::from_le_bytes(c))
        .collect()
}
fn put(b: &mut [u8], v: &[u32]) {
    for (c, w) in b.as_chunks_mut::<4>().0.iter_mut().zip(v) {
        *c = w.to_le_bytes()
    }
}

/// Byte-wise cipher for the tail that does not fill whole words.
fn simple_decrypt(buf: &mut [u8], key: &[u8; 16]) {
    let n = buf.len();
    let mut prev = 0u8;
    for i in 0..n {
        let enc = buf[i];
        let mut v = enc.rotate_left((!(prev as u32)) % 7);
        v ^= key[15 - (i & 15)].rotate_left((prev as u32 + ((n - i) % 7) as u32) % 7);
        buf[i] = v.wrapping_sub(key[i & 15] >> 2);
        prev = enc;
    }
}

fn xxtea_decrypt_block(v: &mut [u32], k: &[u32; 4]) {
    let n = v.len();
    let mx = |y: u32, z: u32, sum: u32, k: u32| {
        ((z >> 5 ^ y << 2).wrapping_add(y >> 3 ^ z << 4)) ^ ((sum ^ y).wrapping_add(k ^ z))
    };
    let mut sum = (6 + 52 / n as u32).wrapping_mul(DELTA);
    let mut y = v[0];
    while sum != 0 {
        let e = (sum >> 2 & 3) as usize;
        for p in (1..n).rev() {
            v[p] = v[p].wrapping_sub(mx(y, v[p - 1], sum, k[(p & 3) ^ e]));
            y = v[p]
        }
        v[0] = v[0].wrapping_sub(mx(y, v[n - 1], sum, k[e]));
        y = v[0];
        sum = sum.wrapping_sub(DELTA);
    }
}

/// One `Read` of the XXTEA stream: 64-byte blocks, then the remaining whole words (if more than one), then the bytes.
fn xxtea_decrypt(buf: &mut [u8], key: &Key) {
    let full = buf.len() / 64 * 64;
    for c in buf[..full].as_chunks_mut::<64>().0 {
        let mut v = words(c);
        xxtea_decrypt_block(&mut v, &key.w);
        put(c, &v)
    }
    let mut rest = &mut buf[full..];
    let n = rest.len() / 4;
    if n > 1 {
        let (a, b) = rest.split_at_mut(n * 4);
        let mut v = words(a);
        xxtea_decrypt_block(&mut v, &key.w);
        put(a, &v);
        rest = b;
    }
    simple_decrypt(rest, &key.b);
}

fn xtea_decrypt(buf: &mut [u8], key: &Key) {
    let k = &key.w;
    let full = buf.len() / 8 * 8;
    for c in buf[..full].as_chunks_mut::<8>().0 {
        let (mut v0, mut v1) = (
            u32::from_le_bytes(c[..4].try_into().unwrap()),
            u32::from_le_bytes(c[4..].try_into().unwrap()),
        );
        let mut sum = DELTA.wrapping_mul(32);
        for _ in 0..32 {
            v1 = v1.wrapping_sub(
                ((v0 << 4 ^ v0 >> 5).wrapping_add(v0))
                    ^ sum.wrapping_add(k[(sum >> 11 & 3) as usize]),
            );
            sum = sum.wrapping_sub(DELTA);
            v0 = v0.wrapping_sub(
                ((v1 << 4 ^ v1 >> 5).wrapping_add(v1)) ^ sum.wrapping_add(k[(sum & 3) as usize]),
            );
        }
        c[..4].copy_from_slice(&v0.to_le_bytes());
        c[4..].copy_from_slice(&v1.to_le_bytes());
    }
    simple_decrypt(&mut buf[full..], &key.b);
}

pub fn md5(msg: &[u8]) -> [u8; 16] {
    const S: [u32; 16] = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let mut m = msg.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0)
    }
    m.extend_from_slice(&((msg.len() as u64) * 8).to_le_bytes());
    let mut h = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    for c in m.as_chunks::<64>().0 {
        let w = words(c);
        let [mut a, mut b, mut cc, mut d] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => (b & cc | !b & d, i),
                1 => (d & b | !d & cc, (5 * i + 1) % 16),
                2 => (b ^ cc ^ d, (3 * i + 5) % 16),
                _ => (cc ^ (b | !d), 7 * i % 16),
            };
            let t = d;
            d = cc;
            cc = b;
            b = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(k[i])
                    .wrapping_add(w[g])
                    .rotate_left(S[i / 16 * 4 + i % 4]),
            );
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, cc, d]) {
            *x = x.wrapping_add(y)
        }
    }
    let mut out = [0u8; 16];
    put(&mut out, &h);
    out
}

struct Cur<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn uleb(&mut self, mut byte: impl FnMut(&mut Self) -> Option<u8>) -> Option<usize> {
        let (mut v, mut s) = (0usize, 0);
        loop {
            let b = byte(self)?;
            v |= ((b & 0x7f) as usize) << s;
            if b & 0x80 == 0 {
                return Some(v);
            }
            s += 7;
            if s > 28 {
                return None;
            }
        }
    }
    fn string(&mut self) -> Option<String> {
        let n = self.uleb(|c| c.take(1).map(|b| b[0]))?;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    /// `n` bytes through one decrypting `Read`
    fn dec(&mut self, n: usize, key: &Key) -> Option<Vec<u8>> {
        let mut v = self.take(n)?.to_vec();
        xxtea_decrypt(&mut v, key);
        Some(v)
    }
    fn dec_u32(&mut self, key: &Key) -> Option<u32> {
        Some(u32::from_le_bytes(self.dec(4, key)?.try_into().ok()?))
    }
    fn dec_string(&mut self, key: &Key) -> Option<String> {
        let n = self.uleb(|c| c.dec(1, key).map(|b| b[0]))?;
        Some(if n == 0 {
            String::new()
        } else {
            String::from_utf8_lossy(&self.dec(n, key)?).into_owned()
        })
    }
}

/// All files of the package as (name, bytes), in package order. `None` if it is not a readable osz2.
pub fn read(pkg: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let mut c = Cur { b: pkg, p: 0 };
    if c.take(3)? != [0xEC, 0x48, 0x4F] {
        return None;
    }
    c.take(1 + 16 + 16)?; // version, IV, metadata hash
    let info_hash = c.take(16)?.to_vec();
    c.take(16)?; // body hash
    let mut meta = std::collections::HashMap::new();
    for _ in 0..c.u32()? {
        let t = u16::from_le_bytes(c.take(2)?.try_into().ok()?);
        meta.insert(t, c.string()?);
    }
    for _ in 0..c.u32()? {
        c.string()?;
        c.u32()?;
    } // file name -> beatmap id
      // MapMetaType 2 = Creator, 9 = BeatmapSetID; .NET Encoding.ASCII maps non-ASCII to '?'
    let seed: Vec<u8> = format!("{}yhxyfjo5{}", meta.get(&2)?, meta.get(&9)?)
        .chars()
        .map(|ch| if ch.is_ascii() { ch as u8 } else { b'?' })
        .collect();
    let b = md5(&seed);
    let key = Key {
        w: words(&b).try_into().ok()?,
        b,
    };
    let mut plain = c.take(64)?.to_vec();
    xtea_decrypt(&mut plain, &key);
    if plain != KNOWN_PLAIN {
        return None;
    }
    let mut len = c.u32()?;
    for i in (0..16).step_by(2) {
        len = len.wrapping_sub(info_hash[i] as u32 | (info_hash[i + 1] as u32) << 17)
    }
    let mut info = Cur {
        b: c.take(len as usize)?,
        p: 0,
    };
    let body = &pkg[c.p..];
    let count = info.dec_u32(&key)?;
    info.dec_u32(&key)?; // first offset
    let mut names = vec![];
    for i in 0..count {
        names.push(info.dec_string(&key)?);
        info.take(16 + 8 + 8)?; // hash, created, modified (each read decrypts on its own, so unused fields can be skipped)
        if i + 1 < count {
            info.dec_u32(&key)?;
        } // next offset
    }
    let mut d = Cur { b: body, p: 0 };
    names
        .into_iter()
        .map(|n| {
            let l = d.dec_u32(&key)? as usize;
            Some((n, d.dec(l, &key)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_builtin_circles() {
        let r = crate::builtin().pop().unwrap();
        let files = read(r.bytes("bgm_welcome_circles").unwrap()).expect("osz2");
        let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names, ["circles.ogg", "nekodex - circles! (peppy).osu"]);
        assert!(files[0].1.starts_with(b"OggS"));
        assert!(files[1].1.starts_with(b"osu file format v14"));
    }

    #[test]
    fn md5_vectors() {
        assert_eq!(
            md5(b""),
            [
                0xd4, 0x1d, 0x8c, 0xd9, 0x8f, 0x00, 0xb2, 0x04, 0xe9, 0x80, 0x09, 0x98, 0xec, 0xf8,
                0x42, 0x7e
            ]
        );
        assert_eq!(
            md5(b"The quick brown fox jumps over the lazy dog"),
            [
                0x9e, 0x10, 0x7d, 0x9d, 0x37, 0x2b, 0xb6, 0x82, 0x6b, 0xd8, 0x1d, 0x35, 0x42, 0xa4,
                0x19, 0xd6
            ]
        );
    }
}
