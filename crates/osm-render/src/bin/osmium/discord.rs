//! Discord Rich Presence (stable's Discord status manager): what the player is doing, shown on their Discord profile, sent over
//! Discord's local IPC socket (`discord-ipc-<0..9>`) by a thread of its own. Like stable it is tried once when enabled: a failed
//! connection (Discord not running, or gone and not back on the next try) ends it until the game restarts, and so does switching
//! the option off (stable's RPC client can't be started again).
use osm_render::bancho::{action, Status};
use std::sync::mpsc::{Receiver, Sender};

/// osu!'s Discord application.
const CLIENT_ID: &str = "367827983903490050";

enum Cmd {
    /// the activity's JSON
    Set(String),
    /// clear the presence, say goodbye and stop
    Stop,
}

#[derive(Default)]
pub struct Discord { tx: Option<Sender<Cmd>>, started: bool, sent: Option<String> }

impl Discord {
    /// cfg DiscordRichPresence: the first enable connects; a disable ends it for good (as in stable).
    pub fn set_enabled(&mut self, on: bool) {
        if on && !self.started {
            self.started = true;
            let (tx, rx) = std::sync::mpsc::channel();
            #[cfg(all(any(unix, windows), not(target_os = "cafe")))]
            std::thread::spawn(move || ipc::run(rx));
            #[cfg(not(all(any(unix, windows), not(target_os = "cafe"))))]
            drop(rx);
            self.tx = Some(tx);
        } else if !on {
            if let Some(tx) = self.tx.take() { let _ = tx.send(Cmd::Stop); }
        }
    }

    /// The activity for Discord, sent when it changed (the RPC library skips identical presences).
    pub fn update(&mut self, activity: String) {
        let Some(tx) = &self.tx else { return };
        if self.sent.as_ref() == Some(&activity) { return }
        let _ = tx.send(Cmd::Set(activity.clone()));
        self.sent = Some(activity);
    }
}

/// Who plays, for the presence: the name and rank on the large image, the user id (signed in) for the match secret.
pub struct Player<'a> { pub name: &'a str, pub rank: i32, pub id: Option<i32> }

/// The activity JSON for a status and the current map's display title (stable's `UpdateStatus` + `UpdateMatch` without a match),
/// as the RPC library serialises it.
pub fn activity(st: &Status, title: &str, p: &Player) -> String {
    let mode = st.mode.min(3);
    let (state, details) = match st.action {
        action::AFK => ("AFK", ""),
        action::OSU_DIRECT => ("Looking for a beatmap", ""),
        // shortcut: no live spectating, so never "Spectating <player>"; add the name once spectating is ported
        action::WATCHING => ("Spectating", title),
        action::PLAYING => (["Clicking circles", "Bashing drums", "Catching fruit", "Smashing keys"][mode as usize], title),
        _ => ("Idle", ""),
    };
    let rank = if p.rank > 0 { format!(" (rank #{})", thousands(p.rank)) } else { String::new() };
    let large_text = format!("{}{rank}", p.name);
    let solo = format!("solo-{}", p.id.map_or("00000000-0000-0000-0000-000000000000".to_string(), |id| id.to_string()));
    // shortcut: no spectate / join secrets (stable's spectate secret while playing): Discord's Spectate / Ask to Join need spectating
    // and multiplayer, add them once those are ported
    let mut j = String::from("{");
    let field = |j: &mut String, k: &str, v: &str| if let Some(v) = valid(v) { j.push_str(&format!("\"{k}\":{},", json_str(&v))) };
    field(&mut j, "state", state);
    field(&mut j, "details", &truncate(details));
    j.push_str("\"assets\":{");
    field(&mut j, "large_image", "osu_logo");
    field(&mut j, "large_text", &large_text);
    field(&mut j, "small_image", &format!("mode_{mode}"));
    field(&mut j, "small_text", ["osu!", "osu!taiko", "osu!catch", "osu!mania"][mode as usize]);
    if j.ends_with(',') { j.pop(); }
    j.push_str("},\"secrets\":{");
    field(&mut j, "match", &encrypt(&solo));
    j.pop();
    j.push_str("},\"instance\":false");
    // the shown game name ("Playing …"), over the application's own "osu!"; stable sends none
    // post.sh builds with OSMIUM_CHANNEL=alpha; local builds show "dev"
    if osm_render::extras::enabled() { j.push_str(&format!(",\"name\":\"osmium!({})\"", option_env!("OSMIUM_CHANNEL").unwrap_or("dev"))); }
    j.push('}');
    j
}

/// The RPC library's string check: trimmed, empty = left out.
fn valid(s: &str) -> Option<String> { let s = s.trim(); (!s.is_empty()).then(|| s.to_string()) }

/// stable's cut to Discord's 128 UTF-8 bytes, ending in an ellipsis.
fn truncate(s: &str) -> String {
    if s.len() <= 128 { return s.to_string() }
    let mut s = s.to_string();
    loop { s.pop(); if s.len() + '…'.len_utf8() <= 128 { break } }
    s + "…"
}

/// stable's secret: MD5 of "discord-crypto-" + the text, as hex.
fn encrypt(s: &str) -> String { osm_render::bancho::md5_hex(format!("discord-crypto-{s}").as_bytes()) }

/// 1234567 → "1,234,567"
fn thousands(n: i32) -> String {
    let d = n.to_string();
    d.chars().enumerate().fold(String::new(), |mut o, (i, c)| { if i > 0 && (d.len() - i) % 3 == 0 { o.push(',') } o.push(c); o })
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"),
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

    trait Pipe: Read + Write {}
    impl<T: Read + Write> Pipe for T {}

    const HANDSHAKE: u32 = 0;
    const FRAME: u32 = 1;
    const CLOSE: u32 = 2;
    const PING: u32 = 3;
    const PONG: u32 = 4;

    /// The first socket that answers: `discord-ipc-<n>` (and snap's on Unix) under the runtime / temp directory, or the named pipe.
    fn connect() -> Option<Box<dyn Pipe>> {
        #[cfg(unix)]
        {
            let dir = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().find_map(std::env::var_os).unwrap_or_else(|| "/tmp".into());
            for n in 0..10 {
                for sub in ["", "snap.discord/"] {
                    if let Ok(s) = std::os::unix::net::UnixStream::connect(std::path::Path::new(&dir).join(format!("{sub}discord-ipc-{n}"))) {
                        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                        return Some(Box::new(s));
                    }
                }
            }
            None
        }
        #[cfg(windows)]
        (0..10).find_map(|n| std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{n}")).ok()).map(|f| Box::new(f) as Box<dyn Pipe>)
    }

    fn write(p: &mut dyn Pipe, op: u32, json: &str) -> bool {
        let mut b = Vec::with_capacity(8 + json.len());
        b.extend_from_slice(&op.to_le_bytes());
        b.extend_from_slice(&(json.len() as u32).to_le_bytes());
        b.extend_from_slice(json.as_bytes());
        p.write_all(&b).and_then(|_| p.flush()).is_ok()
    }

    /// The next frame that isn't a ping (answered); None: the connection is gone or Discord closed it.
    fn read(p: &mut dyn Pipe) -> Option<String> {
        loop {
            let mut h = [0u8; 8];
            p.read_exact(&mut h).ok()?;
            let (op, len) = (u32::from_le_bytes(h[..4].try_into().unwrap()), u32::from_le_bytes(h[4..].try_into().unwrap()));
            let mut d = vec![0; len as usize];
            p.read_exact(&mut d).ok()?;
            let d = String::from_utf8_lossy(&d).into_owned();
            match op {
                PING => { if !write(p, PONG, &d) { return None } }
                PONG => {}
                FRAME => return Some(d),
                _ => return None,
            }
        }
    }

    fn set_activity(p: &mut dyn Pipe, nonce: &mut u64, activity: Option<&str>) -> bool {
        *nonce += 1;
        let cmd = format!("{{\"cmd\":\"SET_ACTIVITY\",\"nonce\":\"{nonce}\",\"args\":{{\"pid\":{},\"activity\":{}}}}}", std::process::id(), activity.unwrap_or("null"));
        // lockstep: Discord answers every command (we subscribe to no events)
        write(p, FRAME, &cmd) && read(p).is_some()
    }

    pub(super) fn run(rx: Receiver<Cmd>) {
        let hello = format!("{{\"v\":1,\"client_id\":\"{CLIENT_ID}\"}}");
        let (mut current, mut nonce) = (None::<String>, 0u64);
        loop {
            // a failed connection disables it (stable's connection-failed handler)
            let Some(mut p) = connect() else { return };
            let ready = write(&mut *p, HANDSHAKE, &hello) && std::iter::from_fn(|| read(&mut *p)).any(|f| f.contains("\"evt\":\"READY\""));
            if ready {
                // the presence set while connecting, then every change
                let mut stop = false;
                while let Ok(c) = rx.try_recv() { match c { Cmd::Set(a) => current = Some(a), Cmd::Stop => stop = true } }
                let mut alive = !stop && current.as_deref().is_none_or(|a| set_activity(&mut *p, &mut nonce, Some(a)));
                while alive && !stop {
                    match rx.recv() {
                        Ok(Cmd::Set(a)) => { alive = set_activity(&mut *p, &mut nonce, Some(&a)); current = Some(a) }
                        Ok(Cmd::Stop) | Err(_) => stop = true,
                    }
                }
                if stop {
                    set_activity(&mut *p, &mut nonce, None);
                    write(&mut *p, CLOSE, &hello);
                    return;
                }
            }
            drop(p);
            // the RPC library's reconnect wait after a lost connection (its back-off, second step)
            match rx.recv_timeout(Duration::from_millis(1690)) {
                Ok(Cmd::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                Ok(Cmd::Set(a)) => current = Some(a),
                Err(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_matches_stable() {
        let st = Status { action: action::PLAYING, mode: 3, ..Status::default() };
        let a = activity(&st, "Artist - Title [Hard]", &Player { name: "Tester", rank: 12345, id: Some(7) });
        assert_eq!(a, format!("{{\"state\":\"Smashing keys\",\"details\":\"Artist - Title [Hard]\",\"assets\":{{\"large_image\":\"osu_logo\",\"large_text\":\"Tester (rank #12,345)\",\"small_image\":\"mode_3\",\"small_text\":\"osu!mania\"}},\"secrets\":{{\"match\":\"{}\"}},\"instance\":false,\"name\":\"osmium!({})\"}}", encrypt("solo-7"), option_env!("OSMIUM_CHANNEL").unwrap_or("dev")));
        let w = Status { action: action::WATCHING, ..Status::default() };
        let a = activity(&w, "A - \"B\" [C]", &Player { name: "", rank: 0, id: None });
        assert!(a.starts_with("{\"state\":\"Spectating\",\"details\":\"A - \\\"B\\\" [C]\",\"assets\":{\"large_image\":\"osu_logo\",\"small_image\":\"mode_0\""), "{a}");
        assert!(a.contains(&encrypt("solo-00000000-0000-0000-0000-000000000000")));
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(thousands(999), "999");
        let t = truncate(&"é".repeat(100));
        assert!(t.len() <= 128 && t.ends_with('…'));
        assert_eq!(truncate("short"), "short");
    }
}
