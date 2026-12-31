//! Online score submission (stable's `Score.Submit`): a multipart POST to `/web/osu-submit-modular-selector.php` whose score line,
//! visual settings and client hash are Rijndael-256-CBC encrypted with a key made from the game's version, plus the replay.

/// A play as it is submitted.
#[derive(Clone, Debug, Default)]
pub struct Score {
    pub map_md5: String,
    pub player: String,
    pub n300: i32,
    pub n100: i32,
    pub n50: i32,
    pub geki: i32,
    pub katu: i32,
    pub miss: i32,
    pub score: i32,
    pub max_combo: i32,
    pub perfect: bool,
    /// "XH", "X", "SH", "S", "A".."D", "F"
    pub grade: String,
    pub mods: i32,
    pub passed: bool,
    /// 0 osu!, 1 taiko, 2 catch, 3 mania
    pub mode: u8,
    /// when it was played, "yyMMddHHmmss"
    pub date: String,
}

/// A submission: the score, its replay (the compressed frames; empty for a failed or quit play), whether the player quit, the fail
/// time (song ms), the play's length (wall ms since it started), the map's visual settings line and its .osb's MD5 ("" without one).
#[derive(Clone, Debug, Default)]
pub struct Submission {
    pub score: Score,
    pub replay: Vec<u8>,
    pub exited: bool,
    pub fail_time: i32,
    pub play_time: i32,
    pub visual: String,
    pub storyboard_md5: String,
}

/// stable's visual settings line: the map's own dim ("" when it has none), its ignore-hitsounds / ignore-skin / no-storyboard flags,
/// whether its background showed and whether it has an .osb.
pub fn visual_line(dim: Option<i32>, flags: [bool; 3], background: bool, osb: bool) -> String {
    let b = |v: bool| if v { "True" } else { "False" };
    format!(
        "{}:{}:{}:{}:{}:{}",
        dim.map_or(String::new(), |d| d.to_string()),
        b(flags[0]),
        b(flags[1]),
        b(flags[2]),
        b(background),
        b(osb)
    )
}

/// Who submits: the signed-in user, their password MD5, supporter status, and what the sign-in sent about the client.
pub struct Sender<'a> {
    pub user: &'a str,
    pub pass_md5: &'a str,
    pub supporter: bool,
    /// the game's version date, "yyyyMMdd"
    pub version: &'a str,
    /// the client hash sent at sign-in, and "md5(install id)|md5(disk serial)"
    pub client_hash: &'a str,
    pub unique_ids: &'a str,
}

fn py_bool(b: bool) -> &'static str {
    if b {
        "True"
    } else {
        "False"
    }
}

impl Score {
    /// The score's online checksum, which the server recomputes to check the score line.
    pub fn checksum(&self, version: &str, client_hash: &str, storyboard_md5: &str) -> String {
        let s = format!(
            "chickenmcnuggets{}o15{}{}smustard{}{}uu{}{}{}{}{}{}{}Q{}{}{}{}{}{}",
            self.n100 + self.n300,
            self.n50,
            self.geki,
            self.katu,
            self.miss,
            self.map_md5,
            self.max_combo,
            py_bool(self.perfect),
            self.player,
            self.score,
            self.grade,
            self.mods,
            py_bool(self.passed),
            self.mode,
            version,
            self.date,
            client_hash,
            storyboard_md5
        );
        crate::bancho::md5_hex(s.as_bytes())
    }

    /// The score line: its fields joined by ':' (a supporter's name gets a trailing space).
    pub fn line(
        &self,
        supporter: bool,
        version: &str,
        client_hash: &str,
        storyboard_md5: &str,
    ) -> String {
        let s = self;
        [
            s.map_md5.clone(),
            format!("{}{}", s.player, if supporter { " " } else { "" }),
            s.checksum(version, client_hash, storyboard_md5),
            s.n300.to_string(),
            s.n100.to_string(),
            s.n50.to_string(),
            s.geki.to_string(),
            s.katu.to_string(),
            s.miss.to_string(),
            s.score.to_string(),
            s.max_combo.to_string(),
            py_bool(s.perfect).into(),
            s.grade.clone(),
            s.mods.to_string(),
            py_bool(s.passed).into(),
            s.mode.to_string(),
            s.date.clone(),
            version.to_string(),
        ]
        .join(":")
    }
}

/// stable's multipart boundary (every request uses this one).
pub const BOUNDARY: &str = "-----------------------------28947758029299";

/// The form's multipart body: the fields in stable's order, then the replay as the file part "score". `iv` is the encryption's
/// 32-byte IV (one for all three encrypted fields).
pub fn form(sub: &Submission, from: &Sender, iv: &[u8; 32]) -> Vec<u8> {
    let key: [u8; 32] = format!("osu!-scoreburgr---------{}", from.version)
        .as_bytes()
        .try_into()
        .expect("the version is 8 digits");
    let enc = |t: &str| base64(&encrypt(&key, iv, t.as_bytes()));
    let line = sub.score.line(
        from.supporter,
        from.version,
        from.client_hash,
        &sub.storyboard_md5,
    );
    let mut fields = vec![
        ("x", if sub.exited { "1" } else { "0" }.to_string()),
        ("ft", sub.fail_time.to_string()),
        ("score", enc(&line)),
        ("fs", enc(&sub.visual)),
        ("bmk", sub.score.map_md5.clone()),
    ];
    if !sub.storyboard_md5.is_empty() {
        fields.push(("sbk", sub.storyboard_md5.clone()))
    }
    fields.extend([
        ("c1", from.unique_ids.to_string()),
        ("st", sub.play_time.to_string()),
        ("pass", from.pass_md5.to_string()),
        ("osuver", from.version.to_string()),
        ("s", enc(from.client_hash)),
        ("i", String::new()),
        ("iv", base64(iv)),
    ]);
    let mut out = vec![];
    for (name, value) in fields {
        out.extend(format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").bytes());
    }
    out.extend(format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"score\"; filename=\"score\"\r\nContent-Type: application/octet-stream\r\n\r\n").bytes());
    out.extend_from_slice(&sub.replay);
    out.extend(format!("\r\n--{BOUNDARY}--\r\n").bytes());
    out
}

/// What the server made of a submission (stable's checks, in its order).
#[derive(Debug, PartialEq)]
pub enum Reply {
    /// refused: the answer has "error:" (the text after "error: ")
    Refused(String),
    /// taken: the answer has the ranking charts ("beatmapId")
    Accepted,
    /// anything else (an empty answer: the server doesn't see the user signed in): try again later
    Retry,
}

pub fn parse_reply(body: &str) -> Reply {
    if body.contains("error:") {
        Reply::Refused(body.replace("error: ", ""))
    } else if body.contains("beatmapId") {
        Reply::Accepted
    } else {
        Reply::Retry
    }
}

/// What stable does with an error answer ("error: <word>"); None: a word it doesn't know (the submission then counts as complete).
#[derive(Debug, PartialEq)]
pub enum ErrorAction {
    /// nothing ("no")
    Quiet,
    /// a notification: a localisation key, or stable's literal text
    Key(&'static str),
    Text(&'static str),
    /// the password was reset (as the sign-in's −7 answer)
    PasswordReset,
    /// the account must be verified (as the sign-in's −8 answer)
    Verify,
    /// the map can't rank: when its status was above pending, a notification and the status goes back to unknown
    Beatmap,
    /// the game is too old: a notification and an update check
    OldVersion,
}

pub fn error_action(word: &str) -> Option<ErrorAction> {
    use ErrorAction::*;
    Some(match word {
        "no" => Quiet,
        "reset" => PasswordReset,
        "verify" => Verify,
        "nouser" => Key("Score_ErrorNoUser"),
        "pass" => Key("Score_ErrorPassword"),
        "ban" | "inactive" => Text("ERROR: Your account is no longer active.  Please send an email to accounts@ppy.sh if you think this is a mistake."),
        "beatmap" => Beatmap,
        "disabled" => Key("Score_ErrorDisabled"),
        "oldver" => OldVersion,
        "bancho" => Text("ERROR: You must be connected to bancho to submit scores. Please check your connection!"),
        _ => return None,
    })
}

/// stable's retry schedule: tries (10 for a pass, 2 otherwise) and the wait before the next one (7.5 s, doubling each time).
pub fn retry_waits(passed: bool) -> impl Iterator<Item = u64> {
    (0..if passed { 10 } else { 2 }).map(|n| 7500u64 << n)
}

pub fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() {
                A[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            })
        }
    }
    s
}

/// Rijndael with 256-bit blocks and key, CBC, PKCS#7 padding to 32 bytes.
pub fn encrypt(key: &[u8; 32], iv: &[u8; 32], data: &[u8]) -> Vec<u8> {
    let (sbox, keys) = (sbox(), expand_key(key));
    let pad = 32 - data.len() % 32;
    let mut buf = data.to_vec();
    buf.resize(data.len() + pad, pad as u8);
    let mut prev = *iv;
    for block in buf.chunks_mut(32) {
        for (b, p) in block.iter_mut().zip(prev) {
            *b ^= p
        }
        encrypt_block(block.try_into().unwrap(), &sbox, &keys);
        prev.copy_from_slice(block);
    }
    buf
}

const ROUNDS: usize = 14;

fn xtime(b: u8) -> u8 {
    b << 1 ^ if b & 0x80 != 0 { 0x1b } else { 0 }
}

fn sbox() -> [u8; 256] {
    let mut s = [0u8; 256];
    // walk GF(2^8) with generator 3 (p) and its inverse (q), applying the affine transform to each inverse
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        p ^= xtime(p);
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09
        }
        s[p as usize] =
            q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4) ^ 0x63;
        if p == 1 {
            break;
        }
    }
    s[0] = 0x63;
    s
}

/// The round keys: (ROUNDS + 1) × 8 words.
fn expand_key(key: &[u8; 32]) -> Vec<[u8; 4]> {
    let sbox = sbox();
    let mut w: Vec<[u8; 4]> = key.chunks(4).map(|c| c.try_into().unwrap()).collect();
    let mut rcon = 1u8;
    for i in 8..8 * (ROUNDS + 1) {
        let mut t = w[i - 1];
        if i % 8 == 0 {
            t = [
                sbox[t[1] as usize] ^ rcon,
                sbox[t[2] as usize],
                sbox[t[3] as usize],
                sbox[t[0] as usize],
            ];
            rcon = xtime(rcon);
        } else if i % 8 == 4 {
            t = t.map(|b| sbox[b as usize]);
        }
        w.push(std::array::from_fn(|k| w[i - 8][k] ^ t[k]));
    }
    w
}

/// One 32-byte block (8 columns of 4 bytes; rows 1-3 shift by 1, 3 and 4 columns).
fn encrypt_block(b: &mut [u8; 32], sbox: &[u8; 256], keys: &[[u8; 4]]) {
    let add = |b: &mut [u8; 32], r: usize| {
        for c in 0..8 {
            for k in 0..4 {
                b[4 * c + k] ^= keys[8 * r + c][k]
            }
        }
    };
    add(b, 0);
    for r in 1..=ROUNDS {
        let s = *b;
        for c in 0..8 {
            for (row, shift) in [0, 1, 3, 4].into_iter().enumerate() {
                b[4 * c + row] = sbox[s[4 * ((c + shift) % 8) + row] as usize]
            }
        }
        if r != ROUNDS {
            for c in b.chunks_mut(4) {
                let a = [c[0], c[1], c[2], c[3]];
                let all = a[0] ^ a[1] ^ a[2] ^ a[3];
                for k in 0..4 {
                    c[k] = a[k] ^ all ^ xtime(a[k] ^ a[(k + 1) % 4])
                }
            }
        }
        add(b, r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Against py3rijndael (the library bancho.py decrypts with).
    #[test]
    fn rijndael_matches_the_server_library() {
        let key = b"osu!-scoreburgr---------20260924";
        let iv: [u8; 32] = std::array::from_fn(|i| i as u8);
        assert_eq!(
            hex(&encrypt(key, &iv, b"hello:world")),
            "3030dad1e1162dae4d73f093c3ba97ae1f75208727854be905d0a106c0b0fc5b"
        );
        let data: Vec<u8> = (0..64).collect();
        assert_eq!(hex(&encrypt(key, &iv, &data)), "70dd93a41230a1e0d4c4971c4d8b262b476af44b39cb45f18efa9ead512117f3d8e08a778fa2c5dfbcfedaf8a69d0ccd51bec2155a58e977a7259e97467fde559bd88a1fadb8a71b4fc5f9b7549d5ba477eaf9a94cdc8cd6b46145dd3be03cba");
    }

    #[test]
    fn base64_pads() {
        assert_eq!(
            [
                base64(b""),
                base64(b"f"),
                base64(b"fo"),
                base64(b"foo"),
                base64(b"foob")
            ],
            ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]
        );
    }

    #[test]
    fn score_line_and_checksum() {
        let s = Score {
            map_md5: "a".repeat(32),
            player: "tester".into(),
            n300: 100,
            n100: 2,
            n50: 1,
            score: 123456,
            max_combo: 500,
            perfect: true,
            grade: "S".into(),
            passed: true,
            date: "261109120000".into(),
            ..Default::default()
        };
        let line = s.line(true, "20260924", "h:", "sb");
        let f: Vec<&str> = line.split(':').collect();
        assert_eq!(f.len(), 18);
        assert_eq!(
            (f[1], f[11], f[12], f[14], f[16], f[17]),
            ("tester ", "True", "S", "True", "261109120000", "20260924")
        );
        let want = crate::bancho::md5_hex(format!("chickenmcnuggets102o1510smustard00uu{}500Truetester123456S0QTrue020260924261109120000h:sb", "a".repeat(32)).as_bytes());
        assert_eq!(f[2], want);
        assert_eq!(parse_reply(""), Reply::Retry);
        assert_eq!(parse_reply("error: no"), Reply::Refused("no".into()));
        assert_eq!(parse_reply("beatmapId:1|beatmapSetId:2"), Reply::Accepted);
        assert_eq!(parse_reply("<html>busy</html>"), Reply::Retry);
        assert_eq!(
            (error_action("no"), error_action("nonsense")),
            (Some(ErrorAction::Quiet), None)
        );
        assert_eq!(retry_waits(false).collect::<Vec<_>>(), [7500, 15000]);
        assert_eq!(
            visual_line(None, [false, true, false], true, false),
            ":False:True:False:True:False"
        );
    }
}
