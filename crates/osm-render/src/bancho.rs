//! Bancho, stable's online server: which server the game talks to, the packets of its HTTP polling protocol, and the signed-in
//! user as the user panel shows it. The connection itself runs on a thread of the game binary (`online.rs`).
//!
//! Server: stable's `-devserver <domain>` start-up argument points every online address at `<sub>.<domain>` (bancho at
//! `c.` / `c4.`, the website at `osu.`, avatars at `a.`, thumbnails at `b.`, ...). osmium takes the same argument, or the
//! `OSMIUM_SERVER` environment variable, or an account picked in the options (`set_server` again). Without one, nothing signs in:
//! osmium never connects to the official server (ppy.sh).
use osm_assets::Image;
use std::sync::{Arc, RwLock};

/// The official server's domain: refused as a server.
const OFFICIAL: &str = "ppy.sh";

/// (leaked: a few short strings per run, so `server()` can hand out `&'static str`)
static SERVER: RwLock<Option<&'static str>> = RwLock::new(None);

/// `raw` names the official server or one of its subdomains (the port, if any, aside).
pub fn is_official(raw: &str) -> bool {
    let s = raw.trim().to_ascii_lowercase();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(&s);
    let host = s
        .split(['/', ':'])
        .next()
        .unwrap_or("")
        .trim_end_matches('.');
    host == OFFICIAL || host.ends_with(&format!(".{OFFICIAL}"))
}

/// A server domain as given by the user ("akatsuki.gg", "https://osu.example.com/", ...) cleaned up to a bare domain, or why it
/// can't be used. The official server and its subdomains are refused.
pub fn parse_server(raw: &str) -> Result<String, String> {
    let s = raw.trim().to_ascii_lowercase();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(&s);
    let s = s.split('/').next().unwrap_or("").trim_end_matches('.');
    if s.is_empty() {
        return Err("no server domain given".into());
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
        || s.starts_with(['.', '-'])
        || s.contains("..")
    {
        return Err(format!("\"{raw}\" is not a server domain"));
    }
    if is_official(s) {
        return Err(
            "osmium doesn't connect to the official osu! server; pick another bancho server".into(),
        );
    }
    Ok(s.to_string())
}

/// Set the server (at start-up, or an account picked in the options); None: no server.
pub fn set_server(domain: Option<String>) {
    *SERVER.write().unwrap() = domain.map(|d| &*Box::leak(d.into_boxed_str()))
}

/// The custom server's domain, if one was set.
pub fn server() -> Option<&'static str> {
    *SERVER.read().unwrap()
}

/// No bancho server: everything online (sign-in, chat, online rankings, multiplayer) is hidden and its shortcuts do nothing; the
/// "Sign In" panel only names the player offline plays are saved under. Unit tests see the online UI.
pub fn offline() -> bool {
    server().is_none() && !cfg!(test)
}

/// Offline: the player name plays are saved under (cfg Username), as the user panel shows it.
pub static OFFLINE_NAME: RwLock<String> = RwLock::new(String::new());

/// A web root: `https://<sub>.<server>`, the official one without a custom server (stable's `General` web roots).
pub fn web(sub: &str) -> String {
    format!("https://{sub}.{}", server().unwrap_or(OFFICIAL))
}

/// Bancho's addresses for the custom server (stable's `-devserver` list); none without one, so nothing signs in.
pub fn endpoints() -> Vec<String> {
    server()
        .map(|d| vec![format!("https://c.{d}"), format!("https://c4.{d}")])
        .unwrap_or_default()
}

/// `md5` of `b` as lowercase hex (stable's `CryptoHelper.GetMd5String`)
pub fn md5_hex(b: &[u8]) -> String {
    osm_assets::osz2::md5(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

// ---- packets ----------------------------------------------------------------------------------------------------------------

/// Client → server packet ids (stable's `RequestType`).
pub mod out {
    pub const CHANGE_ACTION: u16 = 0;
    pub const EXIT: u16 = 2;
    pub const REQUEST_STATUS_UPDATE: u16 = 3;
    pub const PONG: u16 = 4;
    /// a message to a channel (`bMessage`)
    pub const SEND_MESSAGE: u16 = 1;
    /// a private message (`bMessage`, the target a user name)
    pub const SEND_PRIVATE: u16 = 25;
    pub const CHANNEL_JOIN: u16 = 63;
    pub const FRIEND_ADD: u16 = 73;
    pub const FRIEND_REMOVE: u16 = 74;
    pub const CHANNEL_PART: u16 = 78;
    /// which users' stats the server pushes: 0 none, 1 all, 2 friends
    pub const RECEIVE_UPDATES: u16 = 79;
    pub const SET_AWAY: u16 = 82;
    /// stats of these users (`bListInt`)
    pub const USER_STATS_REQUEST: u16 = 85;
    /// presences of these users (`bListInt`)
    pub const PRESENCE_REQUEST: u16 = 97;
    pub const PRESENCE_REQUEST_ALL: u16 = 98;
}

/// Server → client packet ids handled here.
pub mod inc {
    pub const LOGIN_REPLY: u16 = 5;
    pub const PING: u16 = 8;
    pub const USER_STATS: u16 = 11;
    pub const ANNOUNCE: u16 = 24;
    pub const PRIVILEGES: u16 = 71;
    pub const PROTOCOL_VERSION: u16 = 75;
    pub const USER_PRESENCE: u16 = 83;
    pub const RESTART: u16 = 86;
    pub const CHANNEL_INFO_END: u16 = 89;
    pub const SILENCE_END: u16 = 92;
    pub const SWITCH_SERVER: u16 = 103;
    pub const RESTRICTED: u16 = 104;
    pub const MESSAGE: u16 = 7;
    pub const USER_QUIT: u16 = 12;
    pub const TOGGLE_BLOCK_PMS: u16 = 34;
    pub const CHANNEL_JOINED: u16 = 64;
    pub const CHANNEL_AVAILABLE: u16 = 65;
    pub const CHANNEL_REVOKED: u16 = 66;
    pub const CHANNEL_AUTOJOIN: u16 = 67;
    pub const FRIENDS: u16 = 72;
    pub const INVITE: u16 = 88;
    pub const USER_SILENCED: u16 = 94;
    pub const PRESENCE_SINGLE: u16 = 95;
    pub const PRESENCE_BUNDLE: u16 = 96;
    pub const PMS_BLOCKED: u16 = 100;
    pub const TARGET_SILENCED: u16 = 101;
}

/// One packet: id u16, a 0 byte, payload length u32, payload.
pub fn packet(id: u16, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(7 + payload.len());
    v.extend_from_slice(&id.to_le_bytes());
    v.push(0);
    v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    v.extend_from_slice(payload);
    v
}

/// A string as .NET's `BinaryWriter` writes it behind stable's marker: 0x0b, ULEB128 byte length, UTF-8 (null = a single 0).
pub fn write_str(v: &mut Vec<u8>, s: &str) {
    v.push(0x0b);
    let mut n = s.len();
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            v.push(b);
            break;
        }
        v.push(b | 0x80);
    }
    v.extend_from_slice(s.as_bytes());
}

/// The packets in a response body (an incomplete one at the end is dropped).
pub fn split(body: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = vec![];
    let mut p = 0;
    while p + 7 <= body.len() {
        let id = u16::from_le_bytes([body[p], body[p + 1]]);
        let len = u32::from_le_bytes(body[p + 3..p + 7].try_into().unwrap()) as usize;
        let Some(payload) = body.get(p + 7..p + 7 + len) else {
            break;
        };
        out.push((id, payload));
        p += 7 + len;
    }
    out
}

/// Little-endian reader over a payload; reads past the end give None.
pub struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, p: 0 }
    }
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let s = self.b.get(self.p..self.p + N)?.try_into().ok()?;
        self.p += N;
        Some(s)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    pub fn i16(&mut self) -> Option<i16> {
        self.take().map(i16::from_le_bytes)
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_le_bytes)
    }
    pub fn f64(&mut self) -> Option<f64> {
        self.take().map(f64::from_le_bytes)
    }
    pub fn i32(&mut self) -> Option<i32> {
        self.take().map(i32::from_le_bytes)
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    pub fn i64(&mut self) -> Option<i64> {
        self.take().map(i64::from_le_bytes)
    }
    pub fn f32(&mut self) -> Option<f32> {
        self.take().map(f32::from_le_bytes)
    }
    /// stable's string: a 0 byte = null (empty here), any other marker = ULEB128 length + UTF-8
    pub fn str(&mut self) -> Option<String> {
        self.opt_str().map(Option::unwrap_or_default)
    }
    /// a string that may be null
    pub fn opt_str(&mut self) -> Option<Option<String>> {
        if self.u8()? == 0 {
            return Some(None);
        }
        let (mut n, mut shift) = (0usize, 0);
        loop {
            let b = self.u8()?;
            n |= ((b & 0x7f) as usize) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift > 28 {
                return None;
            }
        }
        let s = self.b.get(self.p..self.p + n)?;
        self.p += n;
        Some(Some(String::from_utf8_lossy(s).into_owned()))
    }
}

/// What the user is doing (stable's `bStatus`).
pub mod action {
    pub const IDLE: u8 = 0;
    pub const AFK: u8 = 1;
    pub const PLAYING: u8 = 2;
    pub const MULTIPLAYER: u8 = 5;
    pub const WATCHING: u8 = 6;
    pub const LOBBY: u8 = 11;
    pub const MULTIPLAYING: u8 = 12;
    pub const OSU_DIRECT: u8 = 13;
}

/// A status update (stable's `bStatusUpdate`): action, its text (the map's title), the map's MD5, mods, play mode, beatmap id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub action: u8,
    pub text: String,
    pub checksum: String,
    pub mods: u32,
    pub mode: u8,
    pub beatmap_id: i32,
}

impl Status {
    pub fn write(&self, v: &mut Vec<u8>) {
        v.push(self.action);
        write_str(v, &self.text);
        write_str(v, &self.checksum);
        // (osmium's Lazer mod never goes out)
        v.extend_from_slice(&(self.mods & !(crate::modselect::LAZER as u32)).to_le_bytes());
        v.push(self.mode);
        v.extend_from_slice(&self.beatmap_id.to_le_bytes());
    }
    /// `protocol`: the server's protocol version; up to 10 the mods are an i16
    fn read(r: &mut Reader, protocol: i32) -> Option<Self> {
        let (action, text, checksum) = (r.u8()?, r.str()?, r.str()?);
        let mods = if protocol > 10 {
            r.u32()?
        } else {
            r.i16()? as i32 as u32
        };
        Some(Self {
            action,
            text,
            checksum,
            mods,
            mode: r.u8()?.min(3),
            beatmap_id: r.i32()?,
        })
    }
}

/// A user's statistics (stable's `bUserStats`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub user_id: i32,
    pub status: Status,
    pub ranked_score: i64,
    pub accuracy: f32,
    pub play_count: i32,
    pub total_score: i64,
    pub rank: i32,
    pub pp: i32,
}

/// A user's presence (stable's `bUserPresence`), the parts the client keeps. `is_osu`: on the game (not IRC), given as a positive id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presence {
    pub user_id: i32,
    pub name: String,
    pub timezone: i32,
    pub country: u8,
    pub permissions: u8,
    pub mode: u8,
    pub rank: i32,
    pub is_osu: bool,
    pub lon: f32,
    pub lat: f32,
}

/// A chat message (stable's `bMessage`): sender, text, target (a channel, or the receiving user for a private one), sender's id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatMessage {
    pub sender: String,
    pub text: String,
    pub target: String,
    pub sender_id: i32,
}

impl ChatMessage {
    /// A private message: its target is no channel.
    pub fn private(&self) -> bool {
        !self.target.starts_with('#')
    }
    /// As the client sends it (no sender name or id); multiplayer / spectator channels go out under their shared names.
    pub fn write(&self, v: &mut Vec<u8>) {
        write_str(v, &self.sender);
        write_str(v, &self.text);
        let t = if self.target.starts_with("#mp_") {
            "#multiplayer"
        } else if self.target.starts_with("#spect_") {
            "#spectator"
        } else {
            &self.target
        };
        write_str(v, t);
        v.extend_from_slice(&self.sender_id.to_le_bytes());
    }
}

/// `bListInt`: an i16 count, then the ids.
pub fn int_list(ids: &[i32]) -> Vec<u8> {
    let mut v = (ids.len() as i16).to_le_bytes().to_vec();
    for i in ids {
        v.extend_from_slice(&i.to_le_bytes())
    }
    v
}

/// A lone string payload (`bString`).
pub fn string(s: &str) -> Vec<u8> {
    let mut v = vec![];
    write_str(&mut v, s);
    v
}

/// A decoded server packet.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// the user id, or a failure code (−1 wrong credentials, −2 old client, −3/−4 banned, −5 server error, −6 supporter-only build,
    /// −7 password reset, −8 verification needed)
    LoginReply(i32),
    Ping,
    /// a server message for a notification ("\n" written as a backslash-n)
    Announce(String),
    Stats(Stats),
    Presence(Presence),
    Privileges(i32),
    ProtocolVersion(i32),
    /// the server restarts: reconnect after this many ms
    Restart(i32),
    /// the channel list is complete: the sign-in finished
    ChannelInfoEnd,
    /// seconds left of a silence (≤ 0: none)
    SilenceEnd(i32),
    /// move to another bancho server once idle for this many ms
    SwitchServer(i32),
    Restricted,
    Message(ChatMessage),
    /// a user left (state 0), went IRC-only (1: no longer osu!) or came back to the game (2: osu! again)
    UserQuit(i32, u8),
    ChannelJoined(String),
    /// a channel the user may join: name, topic, user count, joined already (auto-join)
    ChannelAvailable {
        name: String,
        topic: String,
        users: i16,
        joined: bool,
    },
    ChannelRevoked(String),
    Friends(Vec<i32>),
    /// a multiplayer invite (shown as a message)
    Invite(ChatMessage),
    /// this user was silenced: their messages go
    UserSilenced(i32),
    /// users online (ids only; their presence is asked for when needed)
    PresenceIds(Vec<i32>),
    /// a private message didn't go through: the target blocks non-friends / is silenced
    PmsBlocked(String),
    TargetSilenced(String),
    /// the server toggled the "block non-friend PMs" option
    ToggleBlockPms,
    /// anything this client ignores (multiplayer, spectating, ...)
    Other(u16),
}

fn message(r: &mut Reader, protocol: i32) -> Option<ChatMessage> {
    let (sender, text, target) = (r.str()?, r.str()?, r.str()?);
    Some(ChatMessage {
        sender,
        text,
        target,
        sender_id: if protocol > 14 { r.i32()? } else { 0 },
    })
}

fn ids(r: &mut Reader) -> Option<Vec<i32>> {
    (0..r.i16()?.max(0)).map(|_| r.i32()).collect()
}

pub fn decode(id: u16, payload: &[u8], protocol: i32) -> Option<Incoming> {
    let mut r = Reader::new(payload);
    Some(match id {
        inc::LOGIN_REPLY => Incoming::LoginReply(r.i32()?),
        inc::PING => Incoming::Ping,
        inc::ANNOUNCE => Incoming::Announce(r.str()?),
        inc::USER_STATS => {
            let user_id = r.i32()?;
            let status = Status::read(&mut r, protocol)?;
            let (ranked_score, accuracy, play_count, total_score, rank) =
                (r.i64()?, r.f32()?, r.i32()?, r.i64()?, r.i32()?);
            // stable: a negative pp is read again unsigned
            let pp = r.i16()?;
            Incoming::Stats(Stats {
                user_id,
                status,
                ranked_score,
                accuracy,
                play_count,
                total_score,
                rank,
                pp: if pp < 0 { pp as u16 as i32 } else { pp as i32 },
            })
        }
        inc::USER_PRESENCE => {
            // a negative id: an IRC user; 0 is no osu! user either
            let raw = r.i32()?;
            let name = r.str()?;
            let timezone = r.u8()? as i32 - 24;
            let country = r.u8()?;
            let b = r.u8()?;
            let (lon, lat) = (r.f32()?, r.f32()?);
            Incoming::Presence(Presence {
                user_id: raw.abs(),
                name,
                timezone,
                country,
                permissions: b & 0x1f,
                mode: ((b & 0xe0) >> 5).min(3),
                rank: r.i32()?,
                is_osu: raw > 0,
                lon,
                lat,
            })
        }
        inc::MESSAGE => Incoming::Message(message(&mut r, protocol)?),
        inc::INVITE => Incoming::Invite(message(&mut r, protocol)?),
        inc::PMS_BLOCKED => Incoming::PmsBlocked(message(&mut r, protocol)?.target),
        inc::TARGET_SILENCED => Incoming::TargetSilenced(message(&mut r, protocol)?.target),
        inc::USER_QUIT => Incoming::UserQuit(r.i32()?, r.u8()?),
        inc::CHANNEL_JOINED => Incoming::ChannelJoined(r.str()?),
        inc::CHANNEL_AVAILABLE | inc::CHANNEL_AUTOJOIN => Incoming::ChannelAvailable {
            name: r.str()?,
            topic: r.str()?,
            users: r.i16()?,
            joined: id == inc::CHANNEL_AUTOJOIN,
        },
        inc::CHANNEL_REVOKED => Incoming::ChannelRevoked(r.str()?),
        inc::FRIENDS => Incoming::Friends(ids(&mut r)?),
        inc::USER_SILENCED => Incoming::UserSilenced(r.i32()?),
        inc::PRESENCE_SINGLE => Incoming::PresenceIds(vec![r.i32()?]),
        inc::PRESENCE_BUNDLE => Incoming::PresenceIds(ids(&mut r)?),
        inc::TOGGLE_BLOCK_PMS => Incoming::ToggleBlockPms,
        inc::PRIVILEGES => Incoming::Privileges(r.i32()?),
        inc::PROTOCOL_VERSION => Incoming::ProtocolVersion(r.i32()?),
        inc::RESTART => Incoming::Restart(r.i32()?),
        inc::CHANNEL_INFO_END => Incoming::ChannelInfoEnd,
        inc::SILENCE_END => Incoming::SilenceEnd(r.i32()?),
        inc::SWITCH_SERVER => Incoming::SwitchServer(r.i32()?),
        inc::RESTRICTED => Incoming::Restricted,
        _ => Incoming::Other(id),
    })
}

/// The sign-in request body: username, password MD5, then "build|utc offset hours|show city|client hash|block non-friend PMs",
/// each line ending in "\n".
pub fn login_body(
    user: &str,
    pass_md5: &str,
    build: &str,
    utc_hours: i32,
    city: bool,
    client_hash: &str,
    block_pms: bool,
) -> Vec<u8> {
    let b = |v: bool| if v { "1" } else { "0" };
    format!(
        "{user}\n{pass_md5}\n{build}|{utc_hours}|{}|{client_hash}|{}\n",
        b(city),
        b(block_pms)
    )
    .into_bytes()
}

// ---- the signed-in user ------------------------------------------------------------------------------------------------------

/// Score needed for each level (stable's level table).
const TO_NEXT_LEVEL: [i64; 123] = [
    30000,
    100000,
    210000,
    360000,
    550000,
    780000,
    1050000,
    1360000,
    1710000,
    2100000,
    2530000,
    3000000,
    3510000,
    4060000,
    4650000,
    5280000,
    5950000,
    6660000,
    7410000,
    8200000,
    9030000,
    9900000,
    10810000,
    11760000,
    12750000,
    13780000,
    14850000,
    15960000,
    17110000,
    18300000,
    19530000,
    20800000,
    22110000,
    23460000,
    24850000,
    26280000,
    27750000,
    29260000,
    30810000,
    32400000,
    34030000,
    35700000,
    37410000,
    39160000,
    40950000,
    42780000,
    44650000,
    46560000,
    48510000,
    50500000,
    52530000,
    54600000,
    56710000,
    58860000,
    61050000,
    63280000,
    65550000,
    67860000,
    70210001,
    72600001,
    75030002,
    77500003,
    80010006,
    82560010,
    85150019,
    87780034,
    90450061,
    93160110,
    95910198,
    98700357,
    101530643,
    104401157,
    107312082,
    110263748,
    113256747,
    116292144,
    119371859,
    122499346,
    125680824,
    128927482,
    132259468,
    135713043,
    139353477,
    143298259,
    147758866,
    153115959,
    160054726,
    169808506,
    184597311,
    208417160,
    248460887,
    317675597,
    439366075,
    655480935,
    1041527682,
    1733419828,
    2975801691,
    5209033044,
    9225761479,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
    99999999999,
];

/// The level for a total score (whole part = level, fraction = progress to the next).
pub fn level(total_score: i64) -> f32 {
    let (mut left, mut lv) = (total_score, 0f32);
    while left > 0 {
        let need = TO_NEXT_LEVEL[(lv.round_ties_even() as usize).min(TO_NEXT_LEVEL.len() - 1)];
        lv += (left as f32 / need as f32).min(1.0);
        left -= need;
    }
    lv + 1.0
}

/// .NET's "#,0" (en-US): thousands separated by commas.
pub(crate) fn grouped(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// The user panel's info lines (the panel's compact layout: the level last). `never_played` is `User_Neverplayed`.
pub fn info_text(s: &Stats, never_played: &str) -> String {
    // stable: Math.Round(accuracy · 100 (in single precision), 2), half to even
    let acc = ((s.accuracy * 100.0) as f64 * 100.0).round_ties_even() / 100.0;
    let lv = level(s.total_score) as i32;
    if s.pp > 0 {
        format!(
            "Performance:{}pp\nAccuracy:{acc:.2}%\nLv{lv}",
            grouped(s.pp as i64)
        )
    } else if s.ranked_score > 0 {
        let mut n = s.ranked_score as f32;
        let unit = if n > 1e9 {
            n /= 1e9;
            "b"
        } else if n > 1e6 {
            n /= 1e6;
            "m"
        } else {
            n /= 1e3;
            "k"
        };
        let num = if n % 1.0 != 0.0 {
            let t = format!("{:.1}", n);
            let (i, f) = t.split_once('.').unwrap();
            format!("{}.{f}", grouped(i.parse().unwrap_or(0)))
        } else {
            grouped(n as i64)
        };
        format!("Score:{num}{unit}\nAccuracy:{acc:.2}%\nLv{lv}")
    } else {
        never_played.to_string()
    }
}

/// The rank text's colour and alpha (stable's `User.UpdateColour`): fainter the further down, gold for #2-10, blue for #1.
pub fn rank_colour(rank: i32) -> ([u8; 3], u8) {
    match rank {
        r if r > 100000 => ([255; 3], 40),
        r if r > 50000 => ([255; 3], 60),
        r if r > 1000 => ([255; 3], 80),
        r if r > 10 => ([255; 3], 100),
        r if r > 1 => ([244, 218, 73], 120),
        _ => ([88, 171, 248], 120),
    }
}

/// The signed-in user as the user panels draw it.
#[derive(Clone, Default)]
pub struct Me {
    pub id: i32,
    pub name: String,
    pub stats: Option<Stats>,
    /// the avatar (`a.<server>/<id>`), once downloaded
    pub avatar: Option<Arc<Image>>,
    /// the presence's country code and its flag, once downloaded
    pub country: Option<u8>,
    pub flag: Option<Arc<Image>>,
    /// stats were requested then: the panel background flashes crimson over 3000 ms (an instant, as the screens' clocks differ)
    pub flash: Option<std::time::Instant>,
    /// bumped on every change, for the panels' text caches
    pub gen: u64,
    /// the server's permission flags for the user (4: supporter)
    pub privileges: i32,
    /// text shown in place of the stats line until new stats arrive (score submission's "Submitting score...")
    pub info: Option<String>,
    /// stable's `User.Rank`: set by the user's presence and by stats, whichever came last (shown once stats arrived)
    pub rank: i32,
    /// what new stats changed, for the panel's popups (kept while they show)
    pub changes: Vec<StatChange>,
}

/// What one stats update changed (stable's `User.ReceiveUserStats`): the rank ("+3" up, "-1" down), the ranked score ("+1,234",
/// .NET's "0,0": at least two digits) and the accuracy ("+0.12", .NET's "n"; up or down), with the info text they're placed by.
#[derive(Clone, Debug)]
pub struct StatChange {
    pub at: std::time::Instant,
    pub rank: Option<String>,
    pub score: Option<String>,
    pub acc: Option<(String, bool)>,
    pub info_before: String,
}

impl StatChange {
    /// What `new` changed from `old` (the same play mode; `rank`: the last rank shown), placed by `info_before`; None: nothing.
    pub fn between(old: &Stats, new: &Stats, rank: i32, info_before: String) -> Option<Self> {
        let acc = |a: f32| ((a * 100.0) as f64 * 100.0).round_ties_even() / 100.0;
        let (a0, a1) = (acc(old.accuracy), acc(new.accuracy));
        let d = new.ranked_score - old.ranked_score;
        let c = StatChange {
            at: std::time::Instant::now(),
            rank: (new.rank != rank).then(|| {
                format!(
                    "{}{}",
                    if rank > new.rank { "+" } else { "" },
                    rank - new.rank
                )
            }),
            score: (d != 0).then(|| {
                format!(
                    "{}{}",
                    if d > 0 { "+" } else { "" },
                    if d.abs() < 10 {
                        format!("{}0{}", if d < 0 { "-" } else { "" }, d.abs())
                    } else {
                        grouped(d)
                    }
                )
            }),
            acc: (a1 != a0).then(|| {
                let r = ((a1 - a0) * 100.0).round_ties_even() / 100.0;
                (
                    format!(
                        "{}{}{:.2}",
                        if a1 > a0 { "+" } else { "" },
                        if r < 0.0 { "-" } else { "" },
                        r.abs()
                    ),
                    a1 > a0,
                )
            }),
            info_before,
        };
        (c.rank.is_some() || c.score.is_some() || c.acc.is_some()).then_some(c)
    }

    /// Still showing (the longest, the score and accuracy texts, fade over 6 s).
    pub fn live(&self) -> bool {
        self.at.elapsed().as_secs_f64() < 6.0
    }
}

impl Me {
    /// The user's own presence: its rank replaces the shown one (no change popup).
    pub fn receive_presence(&mut self, rank: i32) {
        self.rank = rank
    }

    /// New stats from the server. Changes show only after the first stats and while the play mode stays the same; the rank's
    /// against the last rank from either source.
    pub fn receive_stats(&mut self, s: Stats) {
        self.changes.retain(StatChange::live);
        if let Some(old) = self
            .stats
            .as_ref()
            .filter(|o| o.status.mode == s.status.mode)
        {
            let info = self
                .info
                .clone()
                .unwrap_or_else(|| info_text(old, "Never played"));
            self.changes
                .extend(StatChange::between(old, &s, self.rank, info));
        }
        self.rank = s.rank;
        (self.stats, self.info) = (Some(s), None);
    }
}

/// ISO country codes by presence country code (the order of the country names; "--" unknown).
/// A user lookup by name on the bancho server's web API: (user id, ISO country code, upper case). bancho.py's
/// `/v1/get_player_info?scope=info` answer (`{"player":{"info":{"id":..,"country":"us"}}}`), or the Ripple-style `/api/v1/users`
/// one (`{"id":..,"country":"US"}`).
pub fn parse_player_info(body: &str) -> Option<(i32, Option<String>)> {
    use crate::account::Json;
    let get = |o: &[(String, Json)], k: &str| o.iter().find(|e| e.0 == k).map(|e| e.1.clone());
    let Json::Obj(top) = Json::parse(body)? else {
        return None;
    };
    let user = match get(&top, "player") {
        Some(Json::Obj(p)) => match get(&p, "info") {
            Some(Json::Obj(i)) => i,
            _ => return None,
        },
        _ => top,
    };
    let Some(Json::Num(id)) = get(&user, "id") else {
        return None;
    };
    let country = match get(&user, "country") {
        Some(Json::Str(c)) if c.len() == 2 => Some(c.to_uppercase()),
        _ => None,
    };
    Some((id as i32, country))
}

/// A user lookup by name on servers without a JSON API (iridium!): the profile page `osu.<server>/users/@<name>`, its first
/// `href="/users/<id>"` link and its `flags/<cc>.` image.
pub fn parse_profile_page(html: &str) -> Option<(i32, Option<String>)> {
    let digits = |s: &str| {
        s.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
    };
    let key = "href=\"/users/";
    let id = digits(&html[html.find(key)? + key.len()..]).parse().ok()?;
    let country = html
        .find("flags/")
        .map(|i| &html[i + 6..])
        .filter(|s| {
            s.len() > 2
                && s.as_bytes()[2] == b'.'
                && s[..2].chars().all(|c| c.is_ascii_alphabetic())
        })
        .map(|s| s[..2].to_uppercase());
    Some((id, country))
}

/// A player's id, country and statistics in `mode` (0..3) from a bancho.py `get_player_info?scope=all` reply (`player.stats."<mode>"`)
/// or a Ripple-style `users/full` one (`std` / `taiko` / `ctb` / `mania` at the top, or in Akatsuki's `stats[0]`).
/// Accuracy comes as a percentage; `Stats` holds it as 0..1 like bancho's packet.
pub fn parse_player_stats(body: &str, mode: u8) -> Option<(i32, Option<String>, Option<Stats>)> {
    use crate::account::Json;
    let (id, country) = parse_player_info(body)?;
    let Json::Obj(top) = Json::parse(body)? else {
        return None;
    };
    let get = |o: &[(String, Json)], k: &str| o.iter().find(|e| e.0 == k).map(|e| e.1.clone());
    let obj = |j: Option<Json>| match j {
        Some(Json::Obj(o)) => Some(o),
        _ => None,
    };
    let num = |o: &[(String, Json)], k: &str| match get(o, k) {
        Some(Json::Num(n)) => n,
        _ => 0.0,
    };
    let stats = |s: Vec<(String, Json)>, [pp, acc, rs, ts, plays, rank]: [&str; 6]| Stats {
        user_id: id,
        pp: num(&s, pp) as i32,
        accuracy: (num(&s, acc) / 100.0) as f32,
        ranked_score: num(&s, rs) as i64,
        total_score: num(&s, ts) as i64,
        play_count: num(&s, plays) as i32,
        rank: num(&s, rank) as i32,
        ..Default::default()
    };
    let mode = mode.min(3);
    let bpy = obj(get(&top, "player"))
        .and_then(|p| obj(get(&p, "stats")))
        .and_then(|s| obj(get(&s, &mode.to_string())));
    let s = match bpy {
        Some(s) => Some(stats(s, ["pp", "acc", "rscore", "tscore", "plays", "rank"])),
        None => {
            let ripple = match get(&top, "stats") {
                Some(Json::Arr(a)) => obj(a.first().cloned()),
                _ => Some(top.clone()),
            };
            ripple
                .and_then(|r| obj(get(&r, ["std", "taiko", "ctb", "mania"][mode as usize])))
                .map(|s| {
                    stats(
                        s,
                        [
                            "pp",
                            "accuracy",
                            "ranked_score",
                            "total_score",
                            "playcount",
                            "global_leaderboard_rank",
                        ],
                    )
                })
        }
    };
    Some((id, country, s))
}

/// A player's statistics from a profile page (iridium!, no JSON API): the number after each label in the page's text (the first
/// "Global Ranking" is the current one; the standalone "pp" label is the total). None: not a profile page.
pub fn parse_profile_stats(html: &str) -> Option<Stats> {
    let mut text = String::with_capacity(html.len());
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' => {
                tag = false;
                text.push(' ')
            }
            _ if !tag => text.push(c),
            _ => {}
        }
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let after = |label: &[&str]| {
        words
            .windows(label.len() + 1)
            .find(|w| w[..label.len()] == *label)
            .map(|w| w[label.len()])
    };
    let num = |label: &[&str]| {
        after(label).and_then(|v| {
            v.trim_start_matches('#')
                .trim_end_matches('%')
                .replace(',', "")
                .parse::<f64>()
                .ok()
        })
    };
    num(&["Hit", "Accuracy"])?;
    Some(Stats {
        pp: num(&["pp"]).unwrap_or(0.0) as i32,
        accuracy: (num(&["Hit", "Accuracy"]).unwrap_or(0.0) / 100.0) as f32,
        ranked_score: num(&["Ranked", "Score"]).unwrap_or(0.0) as i64,
        total_score: num(&["Total", "Score"]).unwrap_or(0.0) as i64,
        play_count: num(&["Play", "Count"]).unwrap_or(0.0) as i32,
        rank: num(&["Global", "Ranking"]).unwrap_or(0.0) as i32,
        ..Default::default()
    })
}

/// A player's id, country and statistics from an osu.ppy.sh profile page (`/users/@<name>/<mode>`, no sign-in needed): the page's
/// `data-initial-data` attribute, the profile as HTML-escaped JSON (`user.id`, `user.country_code`, `user.statistics` in the page's mode).
pub fn parse_ppy_profile(html: &str) -> Option<(i32, Option<String>, Option<Stats>)> {
    use crate::account::Json;
    let get = |o: &[(String, Json)], k: &str| o.iter().find(|e| e.0 == k).map(|e| e.1.clone());
    let user = ppy_profile_user(html)?;
    let Some(Json::Num(id)) = get(&user, "id") else {
        return None;
    };
    let country = match get(&user, "country_code") {
        Some(Json::Str(c)) if c.len() == 2 => Some(c.to_uppercase()),
        _ => None,
    };
    let num = |o: &[(String, Json)], k: &str| match get(o, k) {
        Some(Json::Num(n)) => n,
        _ => 0.0,
    };
    let stats = match get(&user, "statistics") {
        Some(Json::Obj(s)) => Some(Stats {
            user_id: id as i32,
            pp: num(&s, "pp").round() as i32,
            accuracy: (num(&s, "hit_accuracy") / 100.0) as f32,
            ranked_score: num(&s, "ranked_score") as i64,
            total_score: num(&s, "total_score") as i64,
            play_count: num(&s, "play_count") as i32,
            rank: num(&s, "global_rank") as i32,
            ..Default::default()
        }),
        _ => None,
    };
    Some((id as i32, country, stats))
}

/// The `user` object of an osu.ppy.sh profile page's `data-initial-data` attribute (HTML-escaped JSON).
fn ppy_profile_user(html: &str) -> Option<Vec<(String, crate::account::Json)>> {
    use crate::account::Json;
    let key = "data-initial-data=\"";
    let raw = &html[html.find(key)? + key.len()..];
    let raw = &raw[..raw.find('"')?];
    let json = raw
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let Json::Obj(top) = Json::parse(&json)? else {
        return None;
    };
    match top.into_iter().find(|e| e.0 == "user")?.1 {
        Json::Obj(user) => Some(user),
        _ => None,
    }
}

/// The team flag's image URL from an osu.ppy.sh profile page (`user.team.flag_url`); None without a team.
pub fn parse_ppy_team_flag(html: &str) -> Option<String> {
    use crate::account::Json;
    let Json::Obj(team) = ppy_profile_user(html)?
        .into_iter()
        .find(|e| e.0 == "team")?
        .1
    else {
        return None;
    };
    match team.into_iter().find(|e| e.0 == "flag_url")?.1 {
        Json::Str(u) => Some(u),
        _ => None,
    }
}

#[test]
fn ppy_profile_page() {
    let html = r#"<div data-initial-data="{&quot;user&quot;:{&quot;id&quot;:2,&quot;username&quot;:&quot;peppy&#039;s&quot;,&quot;country_code&quot;:&quot;AU&quot;,&quot;statistics&quot;:{&quot;pp&quot;:1185.6,&quot;global_rank&quot;:null,&quot;ranked_score&quot;:471908294,&quot;hit_accuracy&quot;:96.8515,&quot;play_count&quot;:7825,&quot;total_score&quot;:2055063235}}}"></div>"#;
    let (id, c, s) = parse_ppy_profile(html).unwrap();
    let s = s.unwrap();
    assert_eq!(
        (id, c.as_deref(), s.pp, s.rank, s.play_count, s.total_score),
        (2, Some("AU"), 1186, 0, 7825, 2055063235)
    );
    assert!((s.accuracy - 0.968515).abs() < 1e-6);
    assert_eq!(parse_ppy_profile("<title>User not found</title>"), None);
    assert_eq!(parse_ppy_team_flag(html), None);
    let team = r#"<div data-initial-data="{&quot;user&quot;:{&quot;id&quot;:3,&quot;team&quot;:{&quot;flag_url&quot;:&quot;https:\/\/assets.ppy.sh\/teams\/flag\/1\/a.png&quot;,&quot;id&quot;:1}}}"></div>"#;
    assert_eq!(
        parse_ppy_team_flag(team).as_deref(),
        Some("https://assets.ppy.sh/teams/flag/1/a.png")
    );
}

#[test]
fn player_stats_from_each_api_and_the_profile_page() {
    let b = r#"{"status":"success","player":{"info":{"id":3,"country":"pt"},"stats":{"0":{"pp":211,"acc":72.93,"rscore":6508293,"tscore":51642404,"plays":246,"rank":2}}}}"#;
    let (id, c, s) = parse_player_stats(b, 0).unwrap();
    let s = s.unwrap();
    assert_eq!(
        (id, c.as_deref(), s.pp, s.rank, s.play_count, s.total_score),
        (3, Some("PT"), 211, 2, 246, 51642404)
    );
    assert!((s.accuracy - 0.7293).abs() < 1e-6);
    let a = r#"{"code":200,"id":7,"country":"PT","stats":[{"std":{"ranked_score":5,"total_score":9,"playcount":130,"accuracy":76.5,"pp":447,"global_leaderboard_rank":2251}}]}"#;
    let s = parse_player_stats(a, 0).unwrap().2.unwrap();
    assert_eq!((s.pp, s.rank, s.play_count), (447, 2251, 130));
    let r = r#"{"code":200,"id":7,"country":"PT","taiko":{"pp":12,"accuracy":50,"global_leaderboard_rank":null}}"#;
    assert_eq!(
        parse_player_stats(r, 1).unwrap().2.map(|s| (s.pp, s.rank)),
        Some((12, 0))
    );
    let html = "<p>Global Ranking #2</p><p>Country Ranking #2</p><span>Global Ranking #1</span><p>Medals</p><p>12</p><p>pp</p><p>211</p>\
        <dt>Ranked Score</dt><dd>6,508,293</dd><dt>Hit Accuracy</dt><dd>72.93%</dd><dt>Play Count</dt><dd>246</dd><p>37pp</p>";
    let s = parse_profile_stats(html).unwrap();
    assert_eq!(
        (s.rank, s.pp, s.ranked_score, s.play_count),
        (2, 211, 6508293, 246)
    );
    assert_eq!(parse_profile_stats("<title>Not found</title>"), None);
}

#[test]
fn player_lookups_read_both_api_shapes() {
    assert_eq!(
        parse_profile_page(r#"<img src="/static/flags/pt.svg"><a href="/users/3" data-no-card>"#),
        Some((3, Some("PT".into())))
    );
    assert_eq!(parse_profile_page("<title>Not found</title>"), None);
    assert_eq!(
        parse_player_info(
            r#"{"status":"success","player":{"info":{"id":3,"name":"x","country":"pt","priv":3}}}"#
        ),
        Some((3, Some("PT".into())))
    );
    assert_eq!(
        parse_player_info(r#"{"code":200,"id":1001,"username":"y","country":"US"}"#),
        Some((1001, Some("US".into())))
    );
    assert_eq!(parse_player_info(r#"{"status":"Player not found."}"#), None);
}

pub const COUNTRY_CODES: [&str; 253] = [
    "--", "AP", "EU", "AD", "AE", "AF", "AG", "AI", "AL", "AM", "AN", "AO", "AQ", "AR", "AS", "AT",
    "AU", "AW", "AZ", "BA", "BB", "BD", "BE", "BF", "BG", "BH", "BI", "BJ", "BM", "BN", "BO", "BR",
    "BS", "BT", "BV", "BW", "BY", "BZ", "CA", "CC", "CD", "CF", "CG", "CH", "CI", "CK", "CL", "CM",
    "CN", "CO", "CR", "CU", "CV", "CX", "CY", "CZ", "DE", "DJ", "DK", "DM", "DO", "DZ", "EC", "EE",
    "EG", "EH", "ER", "ES", "ET", "FI", "FJ", "FK", "FM", "FO", "FR", "FX", "GA", "GB", "GD", "GE",
    "GF", "GH", "GI", "GL", "GM", "GN", "GP", "GQ", "GR", "GS", "GT", "GU", "GW", "GY", "HK", "HM",
    "HN", "HR", "HT", "HU", "ID", "IE", "IL", "IN", "IO", "IQ", "IR", "IS", "IT", "JM", "JO", "JP",
    "KE", "KG", "KH", "KI", "KM", "KN", "KP", "KR", "KW", "KY", "KZ", "LA", "LB", "LC", "LI", "LK",
    "LR", "LS", "LT", "LU", "LV", "LY", "MA", "MC", "MD", "MG", "MH", "MK", "ML", "MM", "MN", "MO",
    "MP", "MQ", "MR", "MS", "MT", "MU", "MV", "MW", "MX", "MY", "MZ", "NA", "NC", "NE", "NF", "NG",
    "NI", "NL", "NO", "NP", "NR", "NU", "NZ", "OM", "PA", "PE", "PF", "PG", "PH", "PK", "PL", "PM",
    "PN", "PR", "PS", "PT", "PW", "PY", "QA", "RE", "RO", "RU", "RW", "SA", "SB", "SC", "SD", "SE",
    "SG", "SH", "SI", "SJ", "SK", "SL", "SM", "SN", "SO", "SR", "ST", "SV", "SY", "SZ", "TC", "TD",
    "TF", "TG", "TH", "TJ", "TK", "TM", "TN", "TO", "TL", "TR", "TT", "TV", "TW", "TZ", "UA", "UG",
    "UM", "US", "UY", "UZ", "VA", "VC", "VE", "VG", "VI", "VN", "VU", "WF", "WS", "YE", "YT", "RS",
    "ZA", "ZM", "ME", "ZW", "A1", "A2", "O1", "AX", "GG", "IM", "JE", "BL", "MF",
];

/// The signed-in user; None = a guest.
pub static ME: RwLock<Option<Me>> = RwLock::new(None);
/// How many times the server has sent the user's permissions (the menu's permission icons come in again each time).
pub static PERMISSION_EVENTS: osm_audio::AtomicU64 = osm_audio::AtomicU64::new(0);

/// The signed-in user is a supporter (stable's permission 4).
pub fn supporter() -> bool {
    ME.read()
        .ok()
        .is_some_and(|m| m.as_ref().is_some_and(|m| m.privileges & 4 != 0))
}

/// Change the signed-in user (None: signed out) and bump its generation.
pub fn update_me(f: impl FnOnce(&mut Option<Me>)) {
    let mut me = ME.write().unwrap();
    let gen = me.as_ref().map_or(0, |m| m.gen);
    f(&mut me);
    if let Some(m) = me.as_mut() {
        m.gen = gen + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_changes_after_the_first_stats() {
        let mut me = Me::default();
        let last = |me: &Me| {
            me.changes
                .last()
                .map(|c| (c.rank.clone(), c.score.clone(), c.acc.clone()))
        };
        me.receive_stats(Stats {
            rank: 10,
            ..Default::default()
        });
        assert!(me.changes.is_empty());
        me.receive_stats(Stats {
            rank: 11,
            ..Default::default()
        });
        assert_eq!(last(&me), Some((Some("-1".into()), None, None)));
        me.receive_stats(Stats {
            rank: 8,
            ranked_score: 5,
            accuracy: 0.9512,
            ..Default::default()
        });
        assert_eq!(
            last(&me),
            Some((
                Some("+3".into()),
                Some("+05".into()),
                Some(("+95.12".into(), true))
            ))
        );
        // the presence's rank is the one the next change counts from, and the one shown
        me.receive_presence(6);
        me.receive_stats(Stats {
            rank: 6,
            ranked_score: 1234,
            accuracy: 0.95,
            ..Default::default()
        });
        assert_eq!(
            last(&me),
            Some((None, Some("+1,229".into()), Some(("-0.12".into(), false))))
        );
        assert_eq!(me.rank, 6);
        let n = me.changes.len();
        me.receive_stats(Stats {
            rank: 9,
            status: Status {
                mode: 1,
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(me.changes.len(), n);
    }

    #[test]
    fn the_official_server_is_refused() {
        for bad in [
            "ppy.sh",
            "PPY.SH",
            "osu.ppy.sh",
            "https://c.ppy.sh/",
            "ppy.sh.",
            "ppy.sh:443",
            "",
        ] {
            assert!(parse_server(bad).is_err(), "{bad}")
        }
        assert_eq!(parse_server("https://Akatsuki.gg/").unwrap(), "akatsuki.gg");
        assert_eq!(parse_server("notppy.sh").unwrap(), "notppy.sh");
        assert_eq!(parse_server("localhost:8080").unwrap(), "localhost:8080");
        assert!(parse_server("a b.com").is_err());
        assert!(
            is_official("https://osu.ppy.sh/home")
                && is_official("ppy.sh:443")
                && !is_official("notppy.sh")
                && !is_official("akatsuki.gg")
        );
    }

    #[test]
    fn packets_round_trip() {
        let mut p = vec![];
        Status {
            action: action::PLAYING,
            text: "Artist - Title [Hard]".into(),
            checksum: "abc".into(),
            mods: 72,
            mode: 0,
            beatmap_id: 42,
        }
        .write(&mut p);
        let body = [
            packet(out::CHANGE_ACTION, &p),
            packet(inc::PING, &[]),
            packet(inc::LOGIN_REPLY, &7i32.to_le_bytes())[..5].to_vec(),
        ]
        .concat();
        let ps = split(&body);
        // the truncated third packet is dropped
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[1], (inc::PING, &[][..]));
        let st = Status::read(&mut Reader::new(ps[0].1), 19).unwrap();
        assert_eq!(
            (st.text.as_str(), st.mods, st.beatmap_id),
            ("Artist - Title [Hard]", 72, 42)
        );
        // a 200-byte string takes a two-byte length
        let mut v = vec![];
        write_str(&mut v, &"x".repeat(200));
        assert_eq!(&v[..3], &[0x0b, 0xc8, 0x01]);
        assert_eq!(Reader::new(&v).str().unwrap().len(), 200);
    }

    #[test]
    fn stats_and_presence_decode() {
        let mut p = 1000i32.to_le_bytes().to_vec();
        Status::default().write(&mut p);
        for v in [
            5_000_000i64.to_le_bytes().to_vec(),
            0.9876f32.to_le_bytes().to_vec(),
            12i32.to_le_bytes().to_vec(),
            40_000i64.to_le_bytes().to_vec(),
            321i32.to_le_bytes().to_vec(),
            (-1i16).to_le_bytes().to_vec(),
        ] {
            p.extend(v)
        }
        let Some(Incoming::Stats(s)) = decode(inc::USER_STATS, &p, 19) else {
            panic!()
        };
        assert_eq!(
            (s.user_id, s.rank, s.pp, s.play_count),
            (1000, 321, 65535, 12)
        );
        let mut p = (-5i32).to_le_bytes().to_vec();
        write_str(&mut p, "peppy");
        p.extend([24 + 9, 38, (2 << 5) | 4]);
        p.extend([0f32.to_le_bytes(), 0f32.to_le_bytes()].concat());
        p.extend(17i32.to_le_bytes());
        assert_eq!(
            decode(inc::USER_PRESENCE, &p, 19),
            Some(Incoming::Presence(Presence {
                user_id: 5,
                name: "peppy".into(),
                timezone: 9,
                country: 38,
                permissions: 4,
                mode: 2,
                rank: 17,
                is_osu: false,
                lon: 0.0,
                lat: 0.0
            }))
        );
    }

    #[test]
    fn chat_packets_decode() {
        let mut p = vec![];
        ChatMessage {
            sender: "peppy".into(),
            text: "hi".into(),
            target: "#osu".into(),
            sender_id: 2,
        }
        .write(&mut p);
        assert_eq!(
            decode(inc::MESSAGE, &p, 19),
            Some(Incoming::Message(ChatMessage {
                sender: "peppy".into(),
                text: "hi".into(),
                target: "#osu".into(),
                sender_id: 2
            }))
        );
        // before protocol 15 there is no sender id
        assert_eq!(
            decode(inc::MESSAGE, &p, 14),
            Some(Incoming::Message(ChatMessage {
                sender: "peppy".into(),
                text: "hi".into(),
                target: "#osu".into(),
                sender_id: 0
            }))
        );
        let mut m = vec![];
        ChatMessage {
            target: "#mp_123".into(),
            ..Default::default()
        }
        .write(&mut m);
        assert!(m.windows(12).any(|w| w == b"#multiplayer"));
        let mut c = string("#lobby");
        write_str(&mut c, "Multiplayer");
        c.extend(7i16.to_le_bytes());
        assert_eq!(
            decode(inc::CHANNEL_AUTOJOIN, &c, 19),
            Some(Incoming::ChannelAvailable {
                name: "#lobby".into(),
                topic: "Multiplayer".into(),
                users: 7,
                joined: true
            })
        );
        assert_eq!(
            decode(inc::PRESENCE_BUNDLE, &int_list(&[3, 4]), 19),
            Some(Incoming::PresenceIds(vec![3, 4]))
        );
        assert_eq!(
            decode(inc::USER_QUIT, &[9, 0, 0, 0, 0], 19),
            Some(Incoming::UserQuit(9, 0))
        );
    }

    #[test]
    fn panel_text() {
        assert_eq!(level(0), 1.0);
        assert_eq!(level(30000) as i32, 2);
        // 30000 for level 1, then 35000 of the 100000 to the next
        assert!((level(65000) - 2.35).abs() < 1e-4);
        let s = Stats {
            pp: 12345,
            accuracy: 0.98765,
            total_score: 30000,
            ..Default::default()
        };
        assert_eq!(
            info_text(&s, "Never played"),
            "Performance:12,345pp\nAccuracy:98.76%\nLv2"
        );
        let s = Stats {
            ranked_score: 1_500_000,
            accuracy: 0.5,
            ..Default::default()
        };
        assert_eq!(
            info_text(&s, "Never played"),
            "Score:1.5m\nAccuracy:50.00%\nLv1"
        );
        assert_eq!(info_text(&Stats::default(), "Never played"), "Never played");
        assert_eq!(grouped(1234567), "1,234,567");
    }
}
