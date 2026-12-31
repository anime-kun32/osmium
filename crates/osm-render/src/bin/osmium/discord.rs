//! Discord Rich Presence (stable's Discord status manager): what the player is doing, shown on their Discord profile, sent over
//! Discord's local IPC socket (`discord-ipc-<0..9>`) by a thread of its own. Like stable it is tried once when enabled: a failed
//! connection (Discord not running, or gone and not back on the next try) ends it until the game restarts, and so does switching
//! the option off (stable's RPC client can't be started again).
use osm_render::bancho::{action, Status};
use std::sync::mpsc::{Receiver, Sender};

/// osu!'s Discord application.
const CLIENT_ID: &str = "367827983903490050";

/// osmium!'s logo for the large image: not an asset of osu!'s application, so Discord fetches it from the public repository
/// (posted builds point here too: keep the file where it is).
const LOGO_URL: &str = "https://raw.githubusercontent.com/nmac101/osmium/master/crates/osm-render/assets/osmium-logo/menu-osu.png";

enum Cmd {
    /// the activity's JSON
    Set(String),
    /// let a user who asked to join in (`SEND_ACTIVITY_JOIN_INVITE`)
    Accept(String),
    /// clear the presence, say goodbye and stop
    Stop,
}

/// What Discord asks of the game (the events stable subscribes to, less Spectate: spectating isn't ported).
#[derive(Debug, PartialEq)]
pub enum Event {
    /// the player clicked Join on someone's presence (or was let in): the join secret
    Join(String),
    /// a friend asks to join the player's match: their Discord user id
    JoinRequest(String),
}

#[derive(Default)]
pub struct Discord {
    tx: Option<Sender<Cmd>>,
    events: Option<Receiver<Event>>,
    started: bool,
    sent: Option<String>,
    /// a Discord join waiting for Bancho (stable retries every 500 ms, 50 times): match id, password, until (game ms)
    pub pending_join: Option<(String, String, f64)>,
}

impl Discord {
    /// cfg DiscordRichPresence: the first enable connects; a disable ends it for good (as in stable).
    pub fn set_enabled(&mut self, on: bool) {
        if on && !self.started {
            self.started = true;
            let (tx, rx) = std::sync::mpsc::channel();
            let (ev_tx, ev_rx) = std::sync::mpsc::channel();
            #[cfg(all(any(unix, windows), not(target_os = "cafe")))]
            std::thread::spawn(move || ipc::run(rx, ev_tx));
            #[cfg(not(all(any(unix, windows), not(target_os = "cafe"))))]
            drop((rx, ev_tx));
            self.tx = Some(tx);
            self.events = Some(ev_rx);
        } else if !on {
            if let Some(tx) = self.tx.take() {
                let _ = tx.send(Cmd::Stop);
            }
        }
    }

    /// Discord's events since the last call.
    pub fn events(&self) -> Vec<Event> {
        self.events
            .as_ref()
            .map_or(vec![], |e| e.try_iter().collect())
    }

    /// Let a user who asked to join in.
    pub fn accept(&self, user_id: String) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::Accept(user_id));
        }
    }

    /// The activity for Discord, sent when it changed (the RPC library skips identical presences).
    pub fn update(&mut self, activity: String) {
        let Some(tx) = &self.tx else { return };
        if self.sent.as_ref() == Some(&activity) {
            return;
        }
        let _ = tx.send(Cmd::Set(activity.clone()));
        self.sent = Some(activity);
    }
}

/// Who plays, for the presence: the name and rank on the large image, the user id (signed in) for the match secret.
pub struct Player<'a> {
    pub name: &'a str,
    pub rank: i32,
    pub id: Option<i32>,
}

/// The multiplayer match the player is in: its id, name, map, slots used / open and password (Discord's party and Ask to Join).
pub struct Party<'a> {
    pub id: i32,
    pub name: &'a str,
    pub beatmap: &'a str,
    pub used: usize,
    pub open: usize,
    pub password: &'a str,
}

/// The activity JSON for a status and the current map's display title (stable's `UpdateStatus` + `UpdateMatch`), as the RPC library
/// serialises it.
pub fn activity(st: &Status, title: &str, p: &Player, party: Option<&Party>) -> String {
    let mode = st.mode.min(3);
    let (state, details) = match st.action {
        action::AFK => ("AFK", ""),
        action::OSU_DIRECT => ("Looking for a beatmap", ""),
        action::LOBBY => ("Looking for a game", ""),
        action::MULTIPLAYER | action::MULTIPLAYING => ("Multiplayer", ""),
        // shortcut: no live spectating, so never "Spectating <player>"; add the name once spectating is ported
        action::WATCHING => ("Spectating", title),
        action::PLAYING => (
            [
                "Clicking circles",
                "Bashing drums",
                "Catching fruit",
                "Smashing keys",
            ][mode as usize],
            title,
        ),
        _ => ("Idle", ""),
    };
    let rank = if p.rank > 0 {
        format!(" (rank #{})", thousands(p.rank))
    } else {
        String::new()
    };
    let large_text = format!("{}{rank}", p.name);
    let solo = format!(
        "solo-{}",
        p.id.map_or("00000000-0000-0000-0000-000000000000".to_string(), |id| id
            .to_string())
    );
    // shortcut: no spectate secret (stable's while playing / in a match): Discord's Spectate needs spectating, add it once that is ported
    // in a match: its name and map, the party, the match's own secrets (the join one is "<id>|<password>|" + its hash)
    let (state, details) = party.map_or((state.to_string(), details.to_string()), |m| {
        (m.name.to_string(), m.beatmap.to_string())
    });
    let hashed = |s: String| format!("{s}|{}", encrypt(&s));
    let mut j = String::from("{");
    let field = |j: &mut String, k: &str, v: &str| {
        if let Some(v) = valid(v) {
            j.push_str(&format!("\"{k}\":{},", json_str(&v)))
        }
    };
    field(&mut j, "state", &state);
    field(&mut j, "details", &truncate(&details));
    j.push_str("\"assets\":{");
    let logo = if osm_render::extras::enabled() {
        LOGO_URL
    } else {
        "osu_logo"
    };
    field(&mut j, "large_image", logo);
    field(&mut j, "large_text", &large_text);
    field(&mut j, "small_image", &format!("mode_{mode}"));
    field(
        &mut j,
        "small_text",
        ["osu!", "osu!taiko", "osu!catch", "osu!mania"][mode as usize],
    );
    if j.ends_with(',') {
        j.pop();
    }
    j.push('}');
    if let Some(m) = party {
        j.push_str(&format!(
            ",\"party\":{{\"id\":{},\"size\":[{},{}]}}",
            json_str(&hashed(m.id.to_string())),
            m.used,
            m.open
        ))
    }
    j.push_str(",\"secrets\":{");
    match party {
        Some(m) => {
            field(
                &mut j,
                "join",
                &hashed(format!("{}|{}", m.id, m.password.replace("//private", ""))),
            );
            field(&mut j, "match", &encrypt(&format!("match-{}", m.id)));
        }
        None => field(&mut j, "match", &encrypt(&solo)),
    }
    j.pop();
    j.push_str("},\"instance\":false");
    // the shown game name ("Playing …"), over the application's own "osu!"; stable sends none
    // post.sh builds with OSMIUM_CHANNEL=alpha; local builds show "dev"
    if osm_render::extras::enabled() {
        j.push_str(&format!(
            ",\"name\":\"osmium!({})\"",
            option_env!("OSMIUM_CHANNEL").unwrap_or("dev")
        ));
    }
    j.push('}');
    j
}

/// A string field's value in an event's JSON (`"key":"..."`, escapes undone).
pub(crate) fn json_field(j: &str, key: &str) -> Option<String> {
    let at = j.find(&format!("\"{key}\":\""))? + key.len() + 4;
    let mut out = String::new();
    let mut c = j[at..].chars();
    while let Some(ch) = c.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match c.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'u' => {
                    let h: String = c.by_ref().take(4).collect();
                    out.push(
                        char::from_u32(u32::from_str_radix(&h, 16).ok()?).unwrap_or('\u{fffd}'),
                    )
                }
                e => out.push(e),
            },
            ch => out.push(ch),
        }
    }
    None
}

/// The RPC library's string check: trimmed, empty = left out.
fn valid(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// stable's cut to Discord's 128 UTF-8 bytes, ending in an ellipsis.
fn truncate(s: &str) -> String {
    if s.len() <= 128 {
        return s.to_string();
    }
    let mut s = s.to_string();
    loop {
        s.pop();
        if s.len() + '…'.len_utf8() <= 128 {
            break;
        }
    }
    s + "…"
}

/// stable's secret: MD5 of "discord-crypto-" + the text, as hex.
fn encrypt(s: &str) -> String {
    osm_render::bancho::md5_hex(format!("discord-crypto-{s}").as_bytes())
}

/// 1234567 → "1,234,567"
fn thousands(n: i32) -> String {
    let d = n.to_string();
    d.chars().enumerate().fold(String::new(), |mut o, (i, c)| {
        if i > 0 && (d.len() - i) % 3 == 0 {
            o.push(',')
        }
        o.push(c);
        o
    })
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[cfg(all(any(unix, windows), not(target_os = "cafe")))]
mod ipc {
    use super::*;
    use std::io::{Read, Write};
    use std::time::Duration;

    trait Pipe: Read + Write {
        /// A byte that has arrived, read without waiting (None: nothing yet).
        fn poll(&mut self) -> Option<u8>;
    }
    #[cfg(unix)]
    impl Pipe for std::os::unix::net::UnixStream {
        fn poll(&mut self) -> Option<u8> {
            self.set_nonblocking(true).ok()?;
            let mut b = [0u8];
            let r = self.read(&mut b);
            let _ = self.set_nonblocking(false);
            matches!(r, Ok(1)).then_some(b[0])
        }
    }
    #[cfg(windows)]
    impl Pipe for std::fs::File {
        fn poll(&mut self) -> Option<u8> {
            use std::os::windows::io::AsRawHandle;
            #[link(name = "kernel32")]
            extern "system" {
                fn PeekNamedPipe(
                    pipe: *mut std::ffi::c_void,
                    buf: *mut std::ffi::c_void,
                    size: u32,
                    read: *mut u32,
                    avail: *mut u32,
                    left: *mut u32,
                ) -> i32;
            }
            let mut avail = 0u32;
            // SAFETY: the handle is this open pipe's; no buffer is passed
            let ok = unsafe {
                PeekNamedPipe(
                    self.as_raw_handle(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut avail,
                    std::ptr::null_mut(),
                )
            };
            let mut b = [0u8];
            (ok != 0 && avail > 0 && matches!(self.read(&mut b), Ok(1))).then_some(b[0])
        }
    }

    const HANDSHAKE: u32 = 0;
    const FRAME: u32 = 1;
    const CLOSE: u32 = 2;
    const PING: u32 = 3;
    const PONG: u32 = 4;

    /// The first socket that answers: `discord-ipc-<n>` (and snap's on Unix) under the runtime / temp directory, or the named pipe.
    fn connect() -> Option<Box<dyn Pipe>> {
        #[cfg(unix)]
        {
            let dir = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
                .iter()
                .find_map(std::env::var_os)
                .unwrap_or_else(|| "/tmp".into());
            for n in 0..10 {
                for sub in ["", "snap.discord/"] {
                    if let Ok(s) = std::os::unix::net::UnixStream::connect(
                        std::path::Path::new(&dir).join(format!("{sub}discord-ipc-{n}")),
                    ) {
                        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                        return Some(Box::new(s));
                    }
                }
            }
            None
        }
        #[cfg(windows)]
        (0..10)
            .find_map(|n| {
                std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(format!(r"\\.\pipe\discord-ipc-{n}"))
                    .ok()
            })
            .map(|f| Box::new(f) as Box<dyn Pipe>)
    }

    fn write(p: &mut dyn Pipe, op: u32, json: &str) -> bool {
        let mut b = Vec::with_capacity(8 + json.len());
        b.extend_from_slice(&op.to_le_bytes());
        b.extend_from_slice(&(json.len() as u32).to_le_bytes());
        b.extend_from_slice(json.as_bytes());
        p.write_all(&b).and_then(|_| p.flush()).is_ok()
    }

    /// The next frame that isn't a ping (answered), `first` its first byte if already read; None: the connection is gone or Discord
    /// closed it.
    fn read(p: &mut dyn Pipe, mut first: Option<u8>) -> Option<String> {
        loop {
            let mut h = [0u8; 8];
            match first.take() {
                Some(b) => {
                    h[0] = b;
                    p.read_exact(&mut h[1..]).ok()?
                }
                None => p.read_exact(&mut h).ok()?,
            }
            let (op, len) = (
                u32::from_le_bytes(h[..4].try_into().unwrap()),
                u32::from_le_bytes(h[4..].try_into().unwrap()),
            );
            let mut d = vec![0; len as usize];
            p.read_exact(&mut d).ok()?;
            let d = String::from_utf8_lossy(&d).into_owned();
            match op {
                PING => {
                    if !write(p, PONG, &d) {
                        return None;
                    }
                }
                PONG => {}
                FRAME => return Some(d),
                _ => return None,
            }
        }
    }

    /// An event frame goes to the game (join, join request); false: it wasn't one.
    fn dispatch(f: &str, ev: &Sender<Event>) -> bool {
        if !f.contains("\"cmd\":\"DISPATCH\"") {
            return false;
        }
        if f.contains("\"evt\":\"ACTIVITY_JOIN\"") {
            if let Some(s) = json_field(f, "secret") {
                let _ = ev.send(Event::Join(s));
            }
        } else if f.contains("\"evt\":\"ACTIVITY_JOIN_REQUEST\"") {
            if let Some(id) = json_field(f, "id") {
                let _ = ev.send(Event::JoinRequest(id));
            }
        }
        true
    }

    /// A command, lockstep: Discord answers every one (events arriving meanwhile are passed on).
    fn command(
        p: &mut dyn Pipe,
        nonce: &mut u64,
        ev: &Sender<Event>,
        cmd: &str,
        rest: &str,
    ) -> bool {
        *nonce += 1;
        if !write(
            p,
            FRAME,
            &format!("{{\"cmd\":\"{cmd}\",\"nonce\":\"{nonce}\",{rest}}}"),
        ) {
            return false;
        }
        loop {
            match read(p, None) {
                Some(f) if dispatch(&f, ev) => {}
                r => return r.is_some(),
            }
        }
    }

    fn set_activity(
        p: &mut dyn Pipe,
        nonce: &mut u64,
        ev: &Sender<Event>,
        activity: Option<&str>,
    ) -> bool {
        command(
            p,
            nonce,
            ev,
            "SET_ACTIVITY",
            &format!(
                "\"args\":{{\"pid\":{},\"activity\":{}}}",
                std::process::id(),
                activity.unwrap_or("null")
            ),
        )
    }

    pub(super) fn run(rx: Receiver<Cmd>, ev: Sender<Event>) {
        let hello = format!("{{\"v\":1,\"client_id\":\"{CLIENT_ID}\"}}");
        let (mut current, mut nonce) = (None::<String>, 0u64);
        loop {
            // a failed connection disables it (stable's connection-failed handler)
            let Some(mut p) = connect() else { return };
            let ready = write(&mut *p, HANDSHAKE, &hello)
                && std::iter::from_fn(|| read(&mut *p, None))
                    .any(|f| f.contains("\"evt\":\"READY\""));
            // (stable's subscription: Join and Join Request; Spectate isn't ported)
            let ready = ready
                && ["ACTIVITY_JOIN", "ACTIVITY_JOIN_REQUEST"].iter().all(|e| {
                    command(
                        &mut *p,
                        &mut nonce,
                        &ev,
                        "SUBSCRIBE",
                        &format!("\"evt\":\"{e}\""),
                    )
                });
            if ready {
                // the presence set while connecting, then every change; the events in between
                let mut stop = false;
                while let Ok(c) = rx.try_recv() {
                    match c {
                        Cmd::Set(a) => current = Some(a),
                        Cmd::Accept(_) => {}
                        Cmd::Stop => stop = true,
                    }
                }
                let mut alive = !stop
                    && current
                        .as_deref()
                        .is_none_or(|a| set_activity(&mut *p, &mut nonce, &ev, Some(a)));
                while alive && !stop {
                    match rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(Cmd::Set(a)) => {
                            alive = set_activity(&mut *p, &mut nonce, &ev, Some(&a));
                            current = Some(a)
                        }
                        Ok(Cmd::Accept(u)) => {
                            alive = command(
                                &mut *p,
                                &mut nonce,
                                &ev,
                                "SEND_ACTIVITY_JOIN_INVITE",
                                &format!("\"args\":{{\"user_id\":{}}}", json_str(&u)),
                            )
                        }
                        Ok(Cmd::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            stop = true
                        }
                        Err(_) => {
                            while let Some(b) = p.poll() {
                                match read(&mut *p, Some(b)) {
                                    Some(f) => {
                                        dispatch(&f, &ev);
                                    }
                                    None => {
                                        alive = false;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                if stop {
                    set_activity(&mut *p, &mut nonce, &ev, None);
                    write(&mut *p, CLOSE, &hello);
                    return;
                }
            }
            drop(p);
            // the RPC library's reconnect wait after a lost connection (its back-off, second step)
            match rx.recv_timeout(Duration::from_millis(1690)) {
                Ok(Cmd::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                Ok(Cmd::Set(a)) => current = Some(a),
                Ok(Cmd::Accept(_)) | Err(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_matches_stable() {
        let st = Status {
            action: action::PLAYING,
            mode: 3,
            ..Status::default()
        };
        let a = activity(
            &st,
            "Artist - Title [Hard]",
            &Player {
                name: "Tester",
                rank: 12345,
                id: Some(7),
            },
            None,
        );
        assert_eq!(a, format!("{{\"state\":\"Smashing keys\",\"details\":\"Artist - Title [Hard]\",\"assets\":{{\"large_image\":\"{LOGO_URL}\",\"large_text\":\"Tester (rank #12,345)\",\"small_image\":\"mode_3\",\"small_text\":\"osu!mania\"}},\"secrets\":{{\"match\":\"{}\"}},\"instance\":false,\"name\":\"osmium!({})\"}}", encrypt("solo-7"), option_env!("OSMIUM_CHANNEL").unwrap_or("dev")));
        let w = Status {
            action: action::WATCHING,
            ..Status::default()
        };
        let a = activity(
            &w,
            "A - \"B\" [C]",
            &Player {
                name: "",
                rank: 0,
                id: None,
            },
            None,
        );
        assert!(a.starts_with(&format!("{{\"state\":\"Spectating\",\"details\":\"A - \\\"B\\\" [C]\",\"assets\":{{\"large_image\":\"{LOGO_URL}\",\"small_image\":\"mode_0\"")), "{a}");
        assert!(a.contains(&encrypt("solo-00000000-0000-0000-0000-000000000000")));
        // in a match: its name and map, the party, the join secret "<id>|<password less //private>|<hash>"
        let m = Status {
            action: action::MULTIPLAYER,
            ..Status::default()
        };
        let a = activity(
            &m,
            "",
            &Player {
                name: "N",
                rank: 0,
                id: Some(7),
            },
            Some(&Party {
                id: 42,
                name: "my game",
                beatmap: "A - B [C]",
                used: 2,
                open: 8,
                password: "pw//private",
            }),
        );
        assert!(
            a.starts_with("{\"state\":\"my game\",\"details\":\"A - B [C]\""),
            "{a}"
        );
        assert!(a.contains(&format!("\"party\":{{\"id\":\"42|{}\",\"size\":[2,8]}},\"secrets\":{{\"join\":\"42|pw|{}\",\"match\":\"{}\"}}", encrypt("42"), encrypt("42|pw"), encrypt("match-42"))), "{a}");
        assert!(activity(
            &Status {
                action: action::LOBBY,
                ..Status::default()
            },
            "",
            &Player {
                name: "N",
                rank: 0,
                id: None
            },
            None
        )
        .starts_with("{\"state\":\"Looking for a game\""));
        let ev = r#"{"cmd":"DISPATCH","data":{"secret":"42|p\"w|abc"},"evt":"ACTIVITY_JOIN","nonce":null}"#;
        assert_eq!(json_field(ev, "secret").as_deref(), Some("42|p\"w|abc"));
        assert_eq!(
            json_field(r#"{"data":{"user":{"id":"123","username":"a"}}}"#, "id").as_deref(),
            Some("123")
        );
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(thousands(999), "999");
        let t = truncate(&"é".repeat(100));
        assert!(t.len() <= 128 && t.ends_with('…'));
        assert_eq!(truncate("short"), "short");
    }
}
